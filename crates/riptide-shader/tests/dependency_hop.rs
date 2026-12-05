//! The #526 workaround must put a volatile private store/load between the
//! raw load's value and the LDS atomic, without changing the load itself.
//!
//! ```text
//! RIPTIDE_526_CONTAINER=<console container> RIPTIDE_DXC=<dxc.exe> \
//!   cargo test -p riptide-shader --test dependency_hop -- --ignored --nocapture
//! ```

use std::env;
use std::process::Command;

#[test]
#[ignore = "requires RIPTIDE_526_CONTAINER and dxc"]
fn the_atomic_operand_hops_through_a_volatile_private_slot() {
    let Ok(path) = env::var("RIPTIDE_526_CONTAINER") else {
        eprintln!("skip: RIPTIDE_526_CONTAINER is not set");
        return;
    };
    let bytes = std::fs::read(&path).unwrap();
    riptide_shader::emit::set_host_max_wave(32);
    let host = riptide_shader::emit::translate(&bytes).expect("translate");
    let out = env::temp_dir().join("riptide-526-hop.dxil");
    std::fs::write(&out, &host.dxil).unwrap();

    let dxc = env::var("RIPTIDE_DXC").unwrap_or_else(|_| "dxc".to_owned());
    let output = Command::new(dxc)
        .arg("-dumpbin")
        .arg(&out)
        .output()
        .expect("run dxc");
    assert!(
        output.status.success(),
        "dxc rejected the translated module"
    );
    let text = String::from_utf8_lossy(&output.stdout);
    eprintln!(
        "volatile stores={} volatile loads={}",
        text.matches("store volatile i32").count(),
        text.matches("load volatile i32").count()
    );
    assert!(
        text.contains("store volatile i32"),
        "the workaround store is missing"
    );
    assert!(
        text.contains("load volatile i32"),
        "the workaround load is missing"
    );
    assert!(
        text.contains("atomicrmw add") && text.contains("addrspace(3)") && text.contains("seq_cst"),
        "the LDS atomic must remain"
    );
    assert!(
        text.contains("rawBufferLoad.f32") || text.contains("rawBufferLoad.i32"),
        "the raw load must remain"
    );
}
