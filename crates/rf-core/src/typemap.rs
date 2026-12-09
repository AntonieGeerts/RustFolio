//! Type-keyed maps used for registries (App) and per-request state (Ctx).

use std::any::{Any, TypeId};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

/// A thread-safe map from type to a single value of that type.
/// Used on [`crate::App`] for boot-time registries (post types, block types, scripts ...).
#[derive(Default)]
pub struct TypeMap {
    map: HashMap<TypeId, Box<dyn Any + Send + Sync>>,
}

impl TypeMap {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn insert<T: Any + Send + Sync>(&mut self, v: T) {
        self.map.insert(TypeId::of::<T>(), Box::new(v));
    }
    pub fn get<T: Any + Send + Sync>(&self) -> Option<&T> {
        self.map.get(&TypeId::of::<T>()).and_then(|b| b.downcast_ref())
    }
    pub fn get_mut<T: Any + Send + Sync>(&mut self) -> Option<&mut T> {
        self.map.get_mut(&TypeId::of::<T>()).and_then(|b| b.downcast_mut())
    }
    /// Get or insert `T::default()`.
    pub fn entry<T: Any + Send + Sync + Default>(&mut self) -> &mut T {
        self.map
            .entry(TypeId::of::<T>())
            .or_insert_with(|| Box::new(T::default()))
            .downcast_mut()
            .expect("typemap type mismatch")
    }
    pub fn contains<T: Any + Send + Sync>(&self) -> bool {
        self.map.contains_key(&TypeId::of::<T>())
    }
}

/// A single-threaded map from type to shared mutable state, used for per-request state.
/// Each entry is an `Rc<RefCell<T>>` so different types can be borrowed simultaneously.
#[derive(Default)]
pub struct LocalTypeMap {
    map: RefCell<HashMap<TypeId, Rc<dyn Any>>>,
}

impl LocalTypeMap {
    /// Get (creating with `Default` on first use) the per-request state of type `T`.
    pub fn get<T: Any + Default>(&self) -> Rc<RefCell<T>> {
        let mut m = self.map.borrow_mut();
        let rc = m
            .entry(TypeId::of::<T>())
            .or_insert_with(|| Rc::new(RefCell::new(T::default())) as Rc<dyn Any>)
            .clone();
        rc.downcast::<RefCell<T>>().unwrap_or_else(|_| panic!("local typemap type mismatch"))
    }
    /// Get existing state without creating it.
    pub fn try_get<T: Any>(&self) -> Option<Rc<RefCell<T>>> {
        let m = self.map.borrow();
        m.get(&TypeId::of::<T>()).cloned().and_then(|rc| rc.downcast::<RefCell<T>>().ok())
    }
    /// Replace the state of type `T`.
    pub fn set<T: Any>(&self, v: T) {
        self.map.borrow_mut().insert(TypeId::of::<T>(), Rc::new(RefCell::new(v)));
    }
    pub fn remove<T: Any>(&self) {
        self.map.borrow_mut().remove(&TypeId::of::<T>());
    }
}
