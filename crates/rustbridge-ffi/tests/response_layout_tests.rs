//! Binary responses must be freed with the layout they were allocated with.

#![allow(non_snake_case, clippy::unwrap_used)]

use async_trait::async_trait;
use rustbridge_core::{Plugin, PluginContext, PluginResult};
use rustbridge_ffi::{
    RbResponse, plugin_call_raw, plugin_init, plugin_shutdown, rb_response_free,
    register_binary_handler,
};
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::ffi::c_void;

thread_local! {
    static MISMATCHED_FREES: Cell<usize> = const { Cell::new(0) };
}

/// Stores each allocation's layout in front of it and compares on free.
struct LayoutCheckingAllocator;

const HEADER: usize = size_of::<Layout>();

fn padded(layout: Layout) -> (Layout, usize) {
    let align = layout.align().max(align_of::<Layout>());
    let offset = HEADER.next_multiple_of(align);
    let padded = Layout::from_size_align(offset + layout.size(), align).unwrap();
    (padded, offset)
}

// SAFETY: delegates to System with a larger layout, rebuilt on free from the
// layout stored in the header rather than the one the caller passes.
unsafe impl GlobalAlloc for LayoutCheckingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let (padded, offset) = padded(layout);
        unsafe {
            let base = System.alloc(padded);
            if base.is_null() {
                return base;
            }
            let ptr = base.add(offset);
            ptr.sub(HEADER).cast::<Layout>().write_unaligned(layout);
            ptr
        }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe {
            let allocated = ptr.sub(HEADER).cast::<Layout>().read_unaligned();
            if allocated != layout {
                MISMATCHED_FREES.with(|count| count.set(count.get() + 1));
            }
            let (padded, offset) = padded(allocated);
            System.dealloc(ptr.sub(offset), padded);
        }
    }
}

#[global_allocator]
static ALLOCATOR: LayoutCheckingAllocator = LayoutCheckingAllocator;

fn mismatched_frees() -> usize {
    MISMATCHED_FREES.with(Cell::get)
}

const MSG_FIVE_BYTES: u32 = 1;

struct TestPlugin;

#[async_trait]
impl Plugin for TestPlugin {
    async fn on_start(&self, _ctx: &PluginContext) -> PluginResult<()> {
        register_binary_handler(MSG_FIVE_BYTES, |_, _| Ok(vec![1, 2, 3, 4, 5]));
        Ok(())
    }

    async fn handle_request(
        &self,
        _ctx: &PluginContext,
        _type_tag: &str,
        _payload: &[u8],
    ) -> PluginResult<Vec<u8>> {
        Ok(Vec::new())
    }

    async fn on_stop(&self, _ctx: &PluginContext) -> PluginResult<()> {
        Ok(())
    }
}

#[test]
fn rb_response_free___response_from_success___matches_allocation() {
    let mut response = RbResponse::success(7u32);

    unsafe { rb_response_free(&mut response) };

    assert_eq!(mismatched_frees(), 0);
}

#[test]
fn rb_response_free___response_from_error___matches_allocation() {
    let mut response = RbResponse::error(1, "message");

    unsafe { rb_response_free(&mut response) };

    assert_eq!(mismatched_frees(), 0);
}

#[test]
fn rb_response_free___response_from_plugin_call_raw___matches_allocation() {
    let plugin: Box<dyn Plugin> = Box::new(TestPlugin);
    let plugin_ptr = Box::into_raw(Box::new(plugin)) as *mut c_void;
    let handle = unsafe { plugin_init(plugin_ptr, std::ptr::null(), 0, None) };
    let mut response = unsafe { plugin_call_raw(handle, MSG_FIVE_BYTES, std::ptr::null(), 0) };
    assert_eq!((response.error_code, response.len), (0, 5));

    unsafe { rb_response_free(&mut response) };

    assert_eq!(mismatched_frees(), 0);
    unsafe { plugin_shutdown(handle) };
}
