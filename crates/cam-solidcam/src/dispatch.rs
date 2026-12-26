//! Minimal late-bound COM automation: `IDispatch` calls with owned VARIANTs.

use std::mem::ManuallyDrop;

use windows::Win32::Foundation::{VARIANT_BOOL, VARIANT_FALSE, VARIANT_TRUE};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, CLSCTX_LOCAL_SERVER, CLSIDFromProgID, COINIT_APARTMENTTHREADED,
    CoCreateInstance, CoInitializeEx, CoUninitialize, DISPATCH_METHOD, DISPATCH_PROPERTYGET,
    DISPPARAMS, EXCEPINFO, IDispatch,
};
use windows::Win32::System::Variant::{
    VAR_CHANGE_FLAGS, VARENUM, VARIANT, VT_BOOL, VT_BSTR, VT_EMPTY, VT_I4, VT_NULL,
    VariantChangeType, VariantClear,
};
use windows::core::{BSTR, GUID, HSTRING, PCWSTR};

use crate::automation::{Reason, Result};

/// User default locale for name lookup and argument conversion.
const LOCALE_USER_DEFAULT: u32 = 0x0400;

/// Run `f` with an automation object created from `prog_id`, on a fresh
/// thread that is a single-threaded apartment for the duration of the call.
///
/// # Errors
///
/// If the thread or COM does not start, `prog_id` is not registered, or `f` fails.
pub fn with_object<T, F>(prog_id: &str, f: F) -> Result<T>
where
    T: Send + 'static,
    F: FnOnce(&Dispatch) -> Result<T> + Send + 'static,
{
    let prog_id = prog_id.to_owned();
    std::thread::Builder::new()
        .name("com-automation".into())
        .spawn(move || {
            let _apartment = Apartment::enter()?;
            let object = Dispatch::create(&prog_id)?;
            f(&object)
        })
        .map_err(|e| Reason::Com(e.to_string()))?
        .join()
        .unwrap_or_else(|_| Err(Reason::Com("automation thread panicked".into()).into()))
}

/// COM initialised on the current thread until dropped.
struct Apartment;

impl Apartment {
    fn enter() -> Result<Self> {
        // SAFETY: paired with CoUninitialize in Drop on the same thread.
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }
            .ok()
            .map_err(|e| Reason::Com(e.message()))?;
        Ok(Apartment)
    }
}

impl Drop for Apartment {
    fn drop(&mut self) {
        // SAFETY: CoInitializeEx succeeded on this thread.
        unsafe { CoUninitialize() };
    }
}

/// An automation object.
#[derive(Debug)]
pub struct Dispatch(IDispatch);

impl Dispatch {
    /// Create the object registered as `prog_id` (in-process or local server).
    ///
    /// # Errors
    ///
    /// If `prog_id` is not registered or its server does not start.
    pub fn create(prog_id: &str) -> Result<Self> {
        let name = HSTRING::from(prog_id);
        // SAFETY: `name` outlives the call.
        let clsid = unsafe { CLSIDFromProgID(PCWSTR(name.as_ptr())) }
            .map_err(|_unknown_class| Reason::NotRegistered(prog_id.to_owned()))?;
        // SAFETY: plain object creation; the interface is reference counted.
        let object: IDispatch = unsafe {
            CoCreateInstance(
                &raw const clsid,
                None,
                CLSCTX_INPROC_SERVER | CLSCTX_LOCAL_SERVER,
            )
        }
        .map_err(|e| Reason::Com(format!("{prog_id}: {}", e.message())))?;
        Ok(Dispatch(object))
    }

    /// Call method `name` with `args` (in source order).
    ///
    /// # Errors
    ///
    /// If the object has no method `name`, or the method fails.
    pub fn call(&self, name: &str, args: &[Variant]) -> Result<Variant> {
        let id = self.id_of(name)?;
        // DISPPARAMS takes arguments last to first. Shallow copies: VARIANT has
        // no destructor, so the values stay owned (and cleared) by `args`.
        let count = u32::try_from(args.len()).map_err(|e| Reason::Com(e.to_string()))?;
        let mut reversed: Vec<VARIANT> = args
            .iter()
            .rev()
            .map(|a| {
                // SAFETY: bitwise copies that are never cleared themselves.
                unsafe { std::ptr::read(&raw const a.0) }
            })
            .collect();
        let params = DISPPARAMS {
            rgvarg: reversed.as_mut_ptr(),
            rgdispidNamedArgs: std::ptr::null_mut(),
            cArgs: count,
            cNamedArgs: 0,
        };
        let mut result = Variant::default();
        let mut exception = EXCEPINFO::default();
        let mut bad_arg = 0u32;
        // SAFETY: all pointers are valid for the duration of the call.
        let outcome = unsafe {
            self.0.Invoke(
                id,
                &GUID::zeroed(),
                LOCALE_USER_DEFAULT,
                DISPATCH_METHOD | DISPATCH_PROPERTYGET,
                &raw const params,
                Some(&raw mut result.0),
                Some(&raw mut exception),
                Some(&raw mut bad_arg),
            )
        };
        drop(reversed);
        let description = exception.bstrDescription.to_string();
        outcome.map_err(|e| Reason::Call {
            name: name.to_owned(),
            message: if description.is_empty() {
                e.message()
            } else {
                description.clone()
            },
        })?;
        Ok(result)
    }

    fn id_of(&self, name: &str) -> Result<i32> {
        let wide = HSTRING::from(name);
        let names = [PCWSTR(wide.as_ptr())];
        let mut id = 0;
        // SAFETY: one name in, one id out.
        unsafe {
            self.0.GetIDsOfNames(
                &GUID::zeroed(),
                names.as_ptr(),
                1,
                LOCALE_USER_DEFAULT,
                &raw mut id,
            )
        }
        .map_err(|e| Reason::Call {
            name: name.to_owned(),
            message: e.message(),
        })?;
        Ok(id)
    }
}

/// An owned VARIANT, cleared on drop.
#[derive(Default)]
pub struct Variant(VARIANT);

impl Drop for Variant {
    fn drop(&mut self) {
        // SAFETY: the variant is initialised (default is VT_EMPTY).
        let _ = unsafe { VariantClear(&raw mut self.0) };
    }
}

impl Variant {
    fn vt(&self) -> VARENUM {
        // SAFETY: the type tag is always initialised.
        unsafe { self.0.Anonymous.Anonymous.vt }
    }

    fn with(
        vt: VARENUM,
        set: impl FnOnce(&mut windows::Win32::System::Variant::VARIANT_0_0_0),
    ) -> Self {
        let mut v = Variant::default();
        // SAFETY: the tag is written together with the matching union field.
        unsafe {
            let inner = &mut *v.0.Anonymous.Anonymous;
            inner.vt = vt;
            set(&mut inner.Anonymous);
        };
        v
    }

    /// `VT_EMPTY` or `VT_NULL`.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        matches!(self.vt(), VT_EMPTY | VT_NULL)
    }

    fn converted(&self, vt: VARENUM) -> Option<Variant> {
        let mut out = Variant::default();
        // SAFETY: both variants are initialised; `out` owns the result.
        unsafe { VariantChangeType(&raw mut out.0, &raw const self.0, VAR_CHANGE_FLAGS(0), vt) }
            .ok()?;
        Some(out)
    }

    /// The value as text ("" when empty or not convertible).
    #[must_use]
    pub fn to_text(&self) -> String {
        if self.is_empty() {
            return String::new();
        }
        self.converted(VT_BSTR)
            // SAFETY: the conversion produced a VT_BSTR.
            .map_or_default(|v| unsafe { v.0.Anonymous.Anonymous.Anonymous.bstrVal.to_string() })
    }

    /// The value as an integer (`None` when empty or not convertible).
    #[must_use]
    pub fn to_i32(&self) -> Option<i32> {
        if self.is_empty() {
            return None;
        }
        self.converted(VT_I4)
            // SAFETY: the conversion produced a VT_I4.
            .map(|v| unsafe { v.0.Anonymous.Anonymous.Anonymous.lVal })
    }

    /// The value as a boolean (false when empty or not convertible).
    #[must_use]
    pub fn to_bool(&self) -> bool {
        self.converted(VT_BOOL)
            // SAFETY: the conversion produced a VT_BOOL.
            .is_some_and(|v| unsafe { v.0.Anonymous.Anonymous.Anonymous.boolVal } != VARIANT_FALSE)
    }
}

impl From<&str> for Variant {
    fn from(value: &str) -> Self {
        Variant::with(VT_BSTR, |u| {
            u.bstrVal = ManuallyDrop::new(BSTR::from(value));
        })
    }
}

impl From<bool> for Variant {
    fn from(value: bool) -> Self {
        let b: VARIANT_BOOL = if value { VARIANT_TRUE } else { VARIANT_FALSE };
        Variant::with(VT_BOOL, |u| u.boolVal = b)
    }
}

impl From<i32> for Variant {
    fn from(value: i32) -> Self {
        Variant::with(VT_I4, |u| u.lVal = value)
    }
}

impl std::fmt::Debug for Variant {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Variant({:?}: {:?})", self.vt().0, self.to_text())
    }
}
