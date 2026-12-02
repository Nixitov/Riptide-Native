//! Deterministic random-input no-panic test for `lower_with` and `patch_typed_load`.
//!
//! Covers three input classes:
//! - raw random bytes (lengths 0..=256) fed directly to `patch_typed_load` and
//!   to `Module::parse` + `lower_with` when parse succeeds;
//! - a valid synthetic module with single-bit flips applied;
//! - the same module with random byte truncations and byte insertions.
//!
//! Each call is wrapped in `std::panic::catch_unwind`. A panic is recorded
//! with its seed, iteration number, and a short hex dump of the input. After
//! all iterations the test fails listing every panic found.
//!
//! Target: ≤ 50 000 total iterations, ≤ ~5 s in a debug build.
//!
//! # Iteration budget
//! ```text
//! RAW_ITERS        20 000   random byte strings 0..=256
//! BIT_FLIP_ITERS   15 000   single-bit flips on the valid module
//! MUTANT_ITERS     15 000   truncations + byte insertions
//! total            50 000
//! ```

use riptide_dxil::{Module, TypedLoadLowering, lower_with, patch_typed_load};
use riptide_dxil_writer as w;

// ----- iteration budgets (reduce all proportionally if the suite is too slow)

/// Random raw byte strings → `patch_typed_load` + maybe `lower_with`.
const RAW_ITERS: usize = 20_000;
/// Single-bit flips on the valid synthetic module.
const BIT_FLIP_ITERS: usize = 15_000;
/// Truncations and random byte insertions on the valid synthetic module.
const MUTANT_ITERS: usize = 15_000;

// ----- PRNG ------------------------------------------------------------------
//
// Same Lehmer / LCG pattern as `tests/random.rs`: seeded with a fixed u64,
// full period on the low 32 bits, used as a cheap deterministic source.

struct Rng(u64);

impl Rng {
    const fn new(seed: u64) -> Self {
        Self(seed)
    }

    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        self.0
    }

    fn next_usize(&mut self, limit: usize) -> usize {
        (self.next() as usize) % limit
    }

    fn fill(&mut self, buf: &mut [u8]) {
        for byte in buf {
            *byte = self.next() as u8;
        }
    }
}

// ----- hex dump helper -------------------------------------------------------

/// Returns at most `max_bytes` bytes of `input` as a hex string, with an
/// ellipsis if the full input is longer.
fn hex_dump(input: &[u8], max_bytes: usize) -> String {
    let truncated = input.len() > max_bytes;
    let show = &input[..input.len().min(max_bytes)];
    let hex: String = show
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<Vec<_>>()
        .join(" ");
    if truncated {
        format!("{hex} … ({} bytes total)", input.len())
    } else {
        format!("{hex} ({} bytes)", input.len())
    }
}

// ----- panic-catch helpers ---------------------------------------------------

/// Wraps a call to `patch_typed_load` in `catch_unwind` and returns a
/// formatted error string if it panicked.
fn check_patch(input: &[u8], seed: u64, iteration: usize) -> Option<String> {
    let result = std::panic::catch_unwind(|| {
        let _ = patch_typed_load(input);
    });
    result.err().map(|_| {
        format!(
            "patch_typed_load panicked: seed={seed} iter={iteration} input={}",
            hex_dump(input, 32)
        )
    })
}

/// Wraps `Module::parse` + `lower_with(Lower)` + `lower_with(Keep)` in
/// `catch_unwind`. Parse failures are silently ignored (they are `Err`, not
/// panics). Returns a formatted error string if any call panicked.
fn check_lower(input: &[u8], seed: u64, iteration: usize) -> Option<String> {
    let result = std::panic::catch_unwind(|| {
        if let Ok(module) = Module::parse(input) {
            let _ = lower_with(&module, TypedLoadLowering::Lower);
            let _ = lower_with(&module, TypedLoadLowering::Keep);
        }
    });
    result.err().map(|_| {
        format!(
            "lower_with panicked: seed={seed} iter={iteration} input={}",
            hex_dump(input, 32)
        )
    })
}

/// Checks both `patch_typed_load` and (if parseable) `lower_with` for a
/// single input. Appends any panic reports to `panics`.
fn check_both(input: &[u8], seed: u64, iteration: usize, panics: &mut Vec<String>) {
    if let Some(msg) = check_patch(input, seed, iteration) {
        panics.push(msg);
    }
    if let Some(msg) = check_lower(input, seed, iteration) {
        panics.push(msg);
    }
}

// ----- valid synthetic module ------------------------------------------------

/// Builds and serialises a small but structurally complete DXIL module via
/// `riptide-dxil-writer`. The module is a no-op `main` function that calls a
/// `callee` declaration once with an `i32` argument, matching the pattern used
/// by the existing unit test in `lower.rs`.
fn synthetic_module() -> Vec<u8> {
    let mut module = w::Module::default();
    let void = module.void();
    let i32_ty = module.int(32);
    let main_ty = module.func_ty(void, vec![]);
    module.function("main", main_ty, None, true);
    let callee_ty = module.func_ty(void, vec![i32_ty]);
    let callee = module.function("callee", callee_ty, Some(w::Attr::NoUnwind), false);
    let arg = module.i32(7);
    let entry = module.new_block();
    module.call(entry, callee, vec![arg]);
    module.terminate(entry, w::Term::Ret);
    module.write(w::Target::host())
}

// ----- regression tests ------------------------------------------------------

/// The operand count used to trigger an allocation of about 68 GB and abort
/// the process (#181).
#[test]
fn patch_typed_load_rejects_oversized_operand_count() {
    let bytes = [
        0x00, 0x00, 0x00, 0x00, 0x21, 0x08, 0x00, 0x00, 0x04, 0x00, 0x00, 0x00, 0x07, 0xff, 0xff,
        0xff, 0xff, 0x1f, 0x00,
    ];
    assert!(patch_typed_load(&bytes).is_err());
}

/// The damaged callee declaration used to panic in the writer (#181).
#[test]
fn lower_with_rejects_bit_flip_in_callee_type() {
    let mut bytes = synthetic_module();
    assert_eq!(bytes[268], 0x0c);
    bytes[268] ^= 0x08;
    let parsed = Module::parse(&bytes);
    assert!(
        parsed.is_ok(),
        "edited synthetic module must still parse: {parsed:?}"
    );
    let module = parsed.unwrap();
    for mode in [TypedLoadLowering::Lower, TypedLoadLowering::Keep] {
        let result = std::panic::catch_unwind(|| lower_with(&module, mode));
        assert!(result.is_ok(), "{mode:?}: lower_with panicked");
    }
}

// ----- main fuzzing test -----------------------------------------------------

#[test]
fn random_input_no_panic() {
    const SEED: u64 = 0xdead_beef_cafe_1234;

    let mut rng = Rng::new(SEED);
    let mut panics: Vec<String> = Vec::new();
    let valid = synthetic_module();

    // ---- phase 1: random raw bytes -----------------------------------------
    //
    // For each iteration we pick a random length in 0..=256 and fill the
    // buffer with random bytes, then check both APIs.
    for i in 0..RAW_ITERS {
        let len = rng.next_usize(257); // 0..=256
        let mut buf = vec![0u8; len];
        rng.fill(&mut buf);
        check_both(&buf, SEED, i, &mut panics);
    }

    // ---- phase 2: single-bit flips on the valid module ---------------------
    //
    // We pick a random bit position inside the module's byte slice and flip it.
    // This produces a module that is only slightly malformed; it exercises
    // code paths that see mostly-valid structure.
    let bits_in_module = valid.len() * 8;
    for i in 0..BIT_FLIP_ITERS {
        let bit = rng.next_usize(bits_in_module);
        let mut buf = valid.clone();
        buf[bit / 8] ^= 1 << (bit % 8);
        check_both(&buf, SEED, RAW_ITERS + i, &mut panics);
    }

    // ---- phase 3: truncations and byte insertions --------------------------
    //
    // Half the MUTANT_ITERS: truncate the valid module to a random non-zero
    // length. The other half: insert a random byte at a random position.
    let half = MUTANT_ITERS / 2;
    for i in 0..half {
        // Truncation: length in 1..=valid.len()
        let len = 1 + rng.next_usize(valid.len());
        let buf = &valid[..len];
        check_both(buf, SEED, RAW_ITERS + BIT_FLIP_ITERS + i, &mut panics);
    }
    for i in 0..half {
        // Byte insertion: insert at a random position in a copy of the module.
        let pos = rng.next_usize(valid.len() + 1);
        let byte = rng.next() as u8;
        let mut buf = Vec::with_capacity(valid.len() + 1);
        buf.extend_from_slice(&valid[..pos]);
        buf.push(byte);
        buf.extend_from_slice(&valid[pos..]);
        check_both(
            &buf,
            SEED,
            RAW_ITERS + BIT_FLIP_ITERS + half + i,
            &mut panics,
        );
    }

    if !panics.is_empty() {
        let count = panics.len();
        let details = panics.join("\n  ");
        panic!(
            "{count} panic(s) found in random_input_no_panic:\n  {details}\n\
             --- Reproduce: set seed to {SEED:#018x} and run the matching iteration."
        );
    }
}
