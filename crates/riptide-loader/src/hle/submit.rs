//! Host command-list registration and queue submission.
//!
//! In `d3d12_xs.rs`, add these hooks for #56:
//! - Device slot 73 (`create_command_list_x`): call
//!   `RECORDER.on_create_list(pointer.cast(), host, requested.kind)` after
//!   successful host creation, before returning the console pointer.
//! - List slots 10 and 139 (`list_reset`): call `RECORDER.on_reset(this.cast())`
//!   only after host Reset succeeds. List slot 9 (`list_close`): call
//!   `RECORDER.on_close(this.cast())` only after host Close succeeds.
//! - List slot 2 (`list_release`): call `RECORDER.on_release(this.cast())`
//!   at the last reference, before releasing the host list.
//! - For each command written to the host, call `RECORDER.note_call(this.cast())`
//!   after forwarding. This applies to real recording slots as they land
//!   (for example, draws 12/13, dispatch 14, copies 15-17, and indirect 61).
//!   Do not call it from the shared `list_call` attempt counter, the current
//!   sync stubs at 131/132, or from lifecycle methods.
//! - Queue slot 35 (`queue_execute_x`): pass the wrapper's `host` field to
//!   `RECORDER.submit_x(queue_host, count, lists, token, flags, &D3d12HostQueue)`.
//!   Keep the thunk's void ABI; the recorder logs rejection. Queue slot 32
//!   (`queue_present_x`): return
//!   `RECORDER.present_x(this.cast(), plane_count, planes, parameters)`.
//! - Queue slot 10 (`queue_execute`) is outside this slice. Its comment about
//!   host list availability is stale. Update the stub test's `DEVICE_MISSING`
//!   expectations for slots 32 and 35 when replacing those stubs.

#![allow(dead_code, reason = "the console hooks land separately in #56")]

use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::sync::{LazyLock, Mutex};

use super::d3d12_xs::{E_NOTIMPL, pc};

pub(crate) static RECORDER: LazyLock<Recorder> = LazyLock::new(|| {
    Recorder::new(|line| {
        eprintln!("{line}");
    })
});

/// The host interface pointer owned by a console list wrapper.
pub(crate) trait HostList {
    fn as_raw(&self) -> *mut c_void;
}

impl HostList for *mut c_void {
    fn as_raw(&self) -> *mut c_void {
        *self
    }
}

pub(crate) trait HostQueue {
    /// # Safety
    ///
    /// The queue and list pointers must be live host interfaces for this
    /// adapter. Do not re-enter the recorder during the host call.
    unsafe fn execute(&self, queue: *mut c_void, lists: &[*mut c_void]);
}

pub(crate) struct D3d12HostQueue;

type HostExecute = unsafe extern "system" fn(*mut c_void, u32, *const *mut c_void);

impl HostQueue for D3d12HostQueue {
    unsafe fn execute(&self, queue: *mut c_void, lists: &[*mut c_void]) {
        let count = u32::try_from(lists.len()).expect("D3D12 command-list count fits in u32");
        // SAFETY: the queue is a live ID3D12CommandQueue. Its first word is
        // the vtable and the PC slot has the HostExecute signature.
        let table = unsafe { *queue.cast::<*const usize>() };
        let address = unsafe { *table.add(pc::queue::EXECUTE_COMMAND_LISTS) };
        let execute: HostExecute = unsafe { std::mem::transmute_copy(&address) };
        // SAFETY: the caller supplies live host command-list interfaces.
        unsafe { execute(queue, count, lists.as_ptr()) };
    }
}

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub(crate) enum SubmitError {
    #[error("null lists array (count={count})")]
    NullLists { count: u32 },
    #[error("zero count with non-null lists array")]
    ZeroCount,
    #[error("null host queue")]
    NullQueue,
    #[error("lists[{index}] is null")]
    NullList { index: usize },
    #[error("lists[{index}]={list:#x}: no host recording")]
    NoHostRecording { index: usize, list: usize },
    #[error("lists[{index}]={list:#x} kind={kind}: list is still open")]
    ListOpen {
        index: usize,
        list: usize,
        kind: u32,
    },
}

struct Recording {
    // Non-owning COM pointer. The wrapper releases it only after deregistration.
    host: usize,
    open: bool,
    calls: u64,
    kind: u32,
}

#[derive(Default)]
struct Tags {
    tokens: HashSet<u64>,
    flags: HashSet<u32>,
}

pub(crate) struct Recorder<L = fn(&str)> {
    lists: Mutex<HashMap<usize, Recording>>,
    tags: Mutex<Tags>,
    log: L,
}

impl<L: Fn(&str)> Recorder<L> {
    pub(crate) fn new(log: L) -> Self {
        Self {
            lists: Mutex::default(),
            tags: Mutex::default(),
            log,
        }
    }

    pub(crate) fn on_create_list(&self, console: *mut c_void, host: impl HostList, kind: u32) {
        self.lists.lock().unwrap().insert(
            console.addr(),
            Recording {
                host: host.as_raw().expose_provenance(),
                open: true,
                calls: 0,
                kind,
            },
        );
    }

    pub(crate) fn on_close(&self, console: *mut c_void) {
        if let Some(list) = self.lists.lock().unwrap().get_mut(&console.addr()) {
            list.open = false;
        }
    }

    pub(crate) fn on_reset(&self, console: *mut c_void) {
        if let Some(list) = self.lists.lock().unwrap().get_mut(&console.addr()) {
            list.open = true;
            list.calls = 0;
        }
    }

    pub(crate) fn on_release(&self, console: *mut c_void) {
        self.lists.lock().unwrap().remove(&console.addr());
    }

    /// Count only commands forwarded to this open host list.
    pub(crate) fn note_call(&self, console: *mut c_void) {
        if let Some(list) = self.lists.lock().unwrap().get_mut(&console.addr())
            && list.open
            && list.host != 0
        {
            list.calls += 1;
        }
    }

    /// Submit all of the named console lists, or none.
    ///
    /// # Safety
    ///
    /// A non-null `lists` with nonzero `count` must point to an aligned,
    /// initialized array of `count` pointers, live and unchanged for the call.
    /// For a host call, `queue_host` and the registered host lists
    /// must be live interfaces accepted by the adapter. The caller must follow
    /// D3D12 rules for list/allocator synchronization and queue compatibility.
    pub(crate) unsafe fn submit_x(
        &self,
        queue_host: *mut c_void,
        count: u32,
        lists: *const *mut c_void,
        token: u64,
        flags: u32,
        host: &dyn HostQueue,
    ) -> Result<(), SubmitError> {
        let (new_token, new_flags) = {
            let mut tags = self.tags.lock().unwrap();
            (tags.tokens.insert(token), tags.flags.insert(flags))
        };
        if new_token || new_flags {
            let caller = crate::thunks::caller();
            let from = if caller == 0 {
                "unknown".to_owned()
            } else {
                crate::boot::describe(caller)
            };
            if new_token {
                (self.log)(&format!("SUBMIT-TOKEN token={token:#x} from {from}"));
            }
            if new_flags {
                (self.log)(&format!("SUBMIT-FLAGS flags={flags:#x} from {from}"));
            }
        }

        let result = (|| {
            if lists.is_null() {
                return Err(SubmitError::NullLists { count });
            }
            if count == 0 {
                return Err(SubmitError::ZeroCount);
            }
            if queue_host.is_null() {
                return Err(SubmitError::NullQueue);
            }
            // SAFETY: pointer and count are valid by contract.
            let lists = unsafe { std::slice::from_raw_parts(lists, count as usize) };
            let registry = self.lists.lock().unwrap();
            let mut host_lists = Vec::new();
            let mut recorded = Vec::new();
            for (index, list) in lists.iter().enumerate() {
                if list.is_null() {
                    return Err(SubmitError::NullList { index });
                }
                let list = list.addr();
                let Some(recording) = registry.get(&list).filter(|recording| recording.host != 0)
                else {
                    return Err(SubmitError::NoHostRecording { index, list });
                };
                if recording.open {
                    return Err(SubmitError::ListOpen {
                        index,
                        list,
                        kind: recording.kind,
                    });
                }
                host_lists.push(std::ptr::with_exposed_provenance_mut(recording.host));
                recorded.push(recording.calls);
            }
            // SAFETY: all handles were validated; keep the lock through the
            // host call so deregistration cannot release a mapped list.
            unsafe { host.execute(queue_host, &host_lists) };
            Ok(recorded)
        })();
        match result {
            Ok(recorded) => {
                (self.log)(&format!(
                    "SUBMIT queue={queue_host:p} lists={count} token={token:#x} flags={flags:#x} recorded={recorded:?}"
                ));
                Ok(())
            }
            Err(error) => {
                (self.log)(&format!("Queue.ExecuteCommandListsX rejected: {error}"));
                Err(error)
            }
        }
    }

    /// Name the retail ABI arguments without reading the plane array or
    /// parameters, presenting, or changing frame statistics.
    pub(crate) fn present_x(
        &self,
        queue: *mut c_void,
        plane_count: u32,
        planes: *const c_void,
        parameters: *const c_void,
    ) -> i32 {
        (self.log)(&format!(
            "MISSING-D3D12 Queue.PresentX queue={queue:p} plane_count={plane_count} planes={planes:p} parameters={parameters:p} -> E_NOTIMPL"
        ));
        E_NOTIMPL
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    #[derive(Default)]
    struct FakeQueue(RefCell<Vec<(usize, Vec<usize>)>>);

    impl HostQueue for FakeQueue {
        unsafe fn execute(&self, queue: *mut c_void, lists: &[*mut c_void]) {
            self.0
                .borrow_mut()
                .push((queue.addr(), lists.iter().map(|list| list.addr()).collect()));
        }
    }

    struct FakeList(usize);

    impl HostList for FakeList {
        fn as_raw(&self) -> *mut c_void {
            handle(self.0)
        }
    }

    fn handle(value: usize) -> *mut c_void {
        std::ptr::without_provenance_mut(value)
    }

    #[test]
    fn submits_the_closed_host_lists_in_console_order_including_empty_lists() {
        let log = RefCell::new(Vec::new());
        let recorder = Recorder::new(|line: &str| log.borrow_mut().push(line.to_owned()));
        let queue = FakeQueue::default();
        recorder.on_create_list(handle(1), FakeList(101), 0);
        recorder.on_create_list(handle(2), FakeList(102), 0);
        recorder.note_call(handle(1));
        recorder.on_close(handle(1));
        recorder.on_close(handle(2));
        let lists = [handle(2), handle(1), handle(2)];
        // SAFETY: the array is live; the fake only observes opaque handles.
        unsafe { recorder.submit_x(handle(3), 3, lists.as_ptr(), 0x1_0000_0007, 8, &queue) }
            .unwrap();

        assert_eq!(*queue.0.borrow(), [(3, vec![102, 101, 102])]);
        assert!(log.borrow().iter().any(|line| line
            == "SUBMIT queue=0x3 lists=3 token=0x100000007 flags=0x8 recorded=[0, 1, 0]"));
    }

    #[test]
    fn rejects_an_entire_batch_if_any_list_has_no_host_recording() {
        let log = RefCell::new(Vec::new());
        let recorder = Recorder::new(|line: &str| log.borrow_mut().push(line.to_owned()));
        let queue = FakeQueue::default();
        recorder.on_create_list(handle(1), FakeList(101), 0);
        recorder.on_close(handle(1));
        recorder.on_create_list(handle(2), FakeList(0), 0);
        recorder.on_close(handle(2));

        for unrecorded in [2, 3] {
            let lists = [handle(1), handle(unrecorded)];
            // SAFETY: the array is live; the fake never dereferences handles.
            let result = unsafe { recorder.submit_x(handle(4), 2, lists.as_ptr(), 0, 0, &queue) };
            assert_eq!(
                result,
                Err(SubmitError::NoHostRecording {
                    index: 1,
                    list: unrecorded,
                })
            );
        }
        assert!(queue.0.borrow().is_empty());
        assert!(
            log.borrow().iter().any(|line| line
                == "Queue.ExecuteCommandListsX rejected: lists[1]=0x2: no host recording")
        );
    }

    #[test]
    fn reset_reopens_the_list_and_starts_a_new_call_count() {
        let log = RefCell::new(Vec::new());
        let recorder = Recorder::new(|line: &str| log.borrow_mut().push(line.to_owned()));
        let queue = FakeQueue::default();
        let lists = [handle(1)];
        let submit = || {
            // SAFETY: the array is live; the fake never dereferences handles.
            unsafe { recorder.submit_x(handle(3), 1, lists.as_ptr(), 0, 0, &queue) }
        };
        recorder.on_create_list(handle(1), FakeList(101), 2);
        let open = Err(SubmitError::ListOpen {
            index: 0,
            list: 1,
            kind: 2,
        });
        assert_eq!(submit(), open);
        recorder.note_call(handle(1));
        recorder.note_call(handle(1));
        recorder.on_close(handle(1));
        recorder.on_reset(handle(1));
        assert_eq!(submit(), open);
        assert!(queue.0.borrow().is_empty());
        recorder.note_call(handle(1));
        recorder.on_close(handle(1));
        recorder.note_call(handle(1));
        submit().unwrap();

        assert_eq!(*queue.0.borrow(), [(3, vec![101])]);
        assert!(
            log.borrow()
                .iter()
                .any(|line| line.ends_with("recorded=[1]"))
        );
    }

    #[test]
    fn final_release_removes_the_mapping_before_submission() {
        let recorder = Recorder::new(|_: &str| {});
        let queue = FakeQueue::default();
        recorder.on_create_list(handle(1), FakeList(101), 0);
        recorder.on_close(handle(1));
        recorder.on_release(handle(1));
        let lists = [handle(1)];
        // SAFETY: the array is live; the fake never dereferences handles.
        let result = unsafe { recorder.submit_x(handle(3), 1, lists.as_ptr(), 0, 0, &queue) };
        assert_eq!(
            result,
            Err(SubmitError::NoHostRecording { index: 0, list: 1 })
        );
        assert!(queue.0.borrow().is_empty());
    }

    #[test]
    fn rejects_null_and_empty_inputs() {
        let recorder = Recorder::new(|_: &str| {});
        let queue = FakeQueue::default();
        let lists = [std::ptr::null_mut()];
        for (host, count, array, expected) in [
            (
                handle(3),
                1,
                std::ptr::null(),
                SubmitError::NullLists { count: 1 },
            ),
            (handle(3), 0, lists.as_ptr(), SubmitError::ZeroCount),
            (
                handle(3),
                1,
                lists.as_ptr(),
                SubmitError::NullList { index: 0 },
            ),
            (
                std::ptr::null_mut(),
                1,
                lists.as_ptr(),
                SubmitError::NullQueue,
            ),
        ] {
            // SAFETY: the array, if non-null, is live; the fake never dereferences handles.
            let result = unsafe { recorder.submit_x(host, count, array, 0, 0, &queue) };
            assert_eq!(result, Err(expected));
        }
        assert!(queue.0.borrow().is_empty());
    }

    #[test]
    fn logs_each_distinct_token_and_flag_value_once_with_caller() {
        let log = RefCell::new(Vec::new());
        let recorder = Recorder::new(|line: &str| log.borrow_mut().push(line.to_owned()));
        let queue = FakeQueue::default();
        recorder.on_create_list(handle(1), FakeList(101), 0);
        recorder.on_close(handle(1));
        let lists = [handle(1)];
        for (token, flags) in [
            (0x1_0000_0007, 8),
            (0x1_0000_0007, 8),
            (0x1_0000_0007, 9),
            (0, 9),
        ] {
            // SAFETY: the array is live; the fake never dereferences handles.
            unsafe { recorder.submit_x(handle(3), 1, lists.as_ptr(), token, flags, &queue) }
                .unwrap();
        }

        let log = log.borrow();
        let tags: Vec<_> = log
            .iter()
            .filter(|line| line.starts_with("SUBMIT-"))
            .collect();
        assert_eq!(tags.len(), 4);
        for (line, expected) in tags.into_iter().zip([
            "SUBMIT-TOKEN token=0x100000007 from ",
            "SUBMIT-FLAGS flags=0x8 from ",
            "SUBMIT-FLAGS flags=0x9 from ",
            "SUBMIT-TOKEN token=0x0 from ",
        ]) {
            assert!(
                line.starts_with(expected) && line.len() > expected.len(),
                "{line}"
            );
        }
        assert_eq!(
            log.iter()
                .filter(|line| line.starts_with("SUBMIT "))
                .count(),
            4
        );
    }

    #[test]
    fn present_x_names_the_arguments_without_following_pointers() {
        let log = RefCell::new(Vec::new());
        let recorder = Recorder::new(|line: &str| log.borrow_mut().push(line.to_owned()));

        assert_eq!(
            recorder.present_x(handle(3), 2, handle(4).cast_const(), handle(5).cast_const()),
            E_NOTIMPL
        );
        assert!(log.borrow().iter().any(|line| line
            == "MISSING-D3D12 Queue.PresentX queue=0x3 plane_count=2 planes=0x4 parameters=0x5 -> E_NOTIMPL"));
    }

    #[repr(C)]
    struct FakeComQueue {
        vtable: *const usize,
        calls: Vec<Vec<usize>>,
    }

    unsafe extern "system" fn fake_com_execute(
        queue: *mut c_void,
        count: u32,
        lists: *const *mut c_void,
    ) {
        // SAFETY: the test supplies a live FakeComQueue and list array.
        let queue = unsafe { &mut *queue.cast::<FakeComQueue>() };
        let lists = unsafe { std::slice::from_raw_parts(lists, count as usize) };
        queue
            .calls
            .push(lists.iter().map(|list| list.addr()).collect());
    }

    #[test]
    fn real_adapter_calls_pc_execute_command_lists_slot_ten() {
        assert_eq!(pc::queue::EXECUTE_COMMAND_LISTS, 10);
        let mut vtable = [0; 11];
        vtable[10] = fake_com_execute as *const () as usize;
        let mut queue = FakeComQueue {
            vtable: vtable.as_ptr(),
            calls: Vec::new(),
        };
        let recorder = Recorder::new(|_: &str| {});
        recorder.on_create_list(handle(1), FakeList(101), 0);
        recorder.on_create_list(handle(2), FakeList(102), 0);
        recorder.on_close(handle(1));
        recorder.on_close(handle(2));
        let lists = [handle(2), handle(1)];
        // SAFETY: the fake COM queue implements the PC slot. Its slot does not
        // dereference the opaque list handles.
        unsafe {
            recorder.submit_x(
                std::ptr::from_mut(&mut queue).cast(),
                2,
                lists.as_ptr(),
                0,
                0,
                &D3d12HostQueue,
            )
        }
        .unwrap();
        assert_eq!(queue.calls, [vec![102, 101]]);
    }
}
