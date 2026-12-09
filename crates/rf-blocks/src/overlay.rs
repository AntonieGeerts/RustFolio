//! Copy-on-write request views of boot registries.
//!
//! Boot registries live in the immutable `App`; WordPress' registries are singletons that
//! themes and plugins also change while a request runs. [`RequestOverlay`] keeps a
//! per-request copy of a boot registry that is only made on the first request-time change,
//! so reading stays free when nothing is registered at request time.

use rf_core::Ctx;
use std::cell::RefCell;
use std::rc::Rc;

/// Per-request copy of the boot registry `T` (`None` until the first change).
pub struct RequestOverlay<T>(pub Option<T>);

impl<T> Default for RequestOverlay<T> {
    fn default() -> Self {
        RequestOverlay(None)
    }
}

/// Read the request's view of registry `T` (the overlay if any, else the boot registry, else
/// an empty registry).
pub fn read<T, R>(ctx: &Ctx, f: impl FnOnce(&T) -> R) -> R
where
    T: Clone + Default + Send + Sync + 'static,
{
    if let Some(rc) = ctx.state.try_get::<RequestOverlay<T>>() {
        let o = rc.borrow();
        if let Some(reg) = o.0.as_ref() {
            return f(reg);
        }
    }
    match ctx.reg::<T>() {
        Some(reg) => f(reg),
        None => f(&T::default()),
    }
}

/// Change the request's view of registry `T` (copies the boot registry on first use).
pub fn write<T, R>(ctx: &Ctx, f: impl FnOnce(&mut T) -> R) -> R
where
    T: Clone + Default + Send + Sync + 'static,
{
    let rc: Rc<RefCell<RequestOverlay<T>>> = ctx.st::<RequestOverlay<T>>();
    let mut o = rc.borrow_mut();
    let reg = o.0.get_or_insert_with(|| ctx.reg::<T>().cloned().unwrap_or_default());
    f(reg)
}
