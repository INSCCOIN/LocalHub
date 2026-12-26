#[allow(
    non_snake_case,
    non_upper_case_globals,
    non_camel_case_types,
    dead_code,
    clippy::all
)]
pub mod Microsoft {
    pub mod Web {
        pub mod WebView2 {
            pub mod Win32 {
                mod windows_core {
                    // LocalHub patch: on non-MSVC targets the loader DLL is embedded in the
                    // executable and resolved at run time (see loader.rs) rather than being
                    // a load-time import, so the app ships as one file.
                    macro_rules! link_webview2 {
                        ($library:literal $abi:literal fn $name:ident($($arg:ident : $ty:ty),* $(,)?) -> $ret:ty) => (
                            #[cfg(target_env = "msvc")]
                            #[link(name = "WebView2LoaderStatic", kind = "static")]
                            extern $abi {
                                fn $name($($arg: $ty),*) -> $ret;
                            }
                            #[cfg(not(target_env = "msvc"))]
                            unsafe fn $name($($arg: $ty),*) -> $ret {
                                type F = unsafe extern $abi fn($($ty),*) -> $ret;
                                let p = crate::loader::symbol(concat!(stringify!($name), "\0"));
                                if p.is_null() {
                                    // HRESULT_FROM_WIN32(ERROR_MOD_NOT_FOUND)
                                    return ::windows_core::HRESULT(0x8007007Eu32 as i32);
                                }
                                unsafe { core::mem::transmute::<*const core::ffi::c_void, F>(p)($($arg),*) }
                            }
                        )
                    }

                    pub(crate) use ::windows_core::*;
                    pub(crate) use link_webview2 as link;
                }

                include!("bindings.rs");
            }
        }
    }
}

#[cfg(not(target_env = "msvc"))]
mod loader;

pub mod declared_interfaces;

#[cfg(test)]
mod test {
    use windows_core::w;

    use crate::Microsoft::Web::WebView2::Win32::*;

    #[test]
    fn compare_eq() {
        let mut result = 1;
        unsafe { CompareBrowserVersions(w!("1.0.0"), w!("1.0.0"), &mut result) }.unwrap();
        assert_eq!(0, result);
    }

    #[test]
    fn compare_lt() {
        let mut result = 0;
        unsafe { CompareBrowserVersions(w!("1.0.0"), w!("1.0.1"), &mut result) }.unwrap();
        assert_eq!(-1, result);
    }

    #[test]
    fn compare_gt() {
        let mut result = 0;
        unsafe { CompareBrowserVersions(w!("2.0.0"), w!("1.0.1"), &mut result) }.unwrap();
        assert_eq!(1, result);
    }
}
