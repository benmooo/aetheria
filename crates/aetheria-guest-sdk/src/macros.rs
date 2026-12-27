//! Zero-`unsafe` adapter and declarative macros bridging [`crate::GuestPlugin`]
//! implementations to [`aetheria_script::StaticGuestPlugin`].

use aetheria_script::{ScriptError, ScriptHostApi, StaticGuestPlugin};

use crate::{GuestHost, GuestPlugin};

/// Zero-`unsafe` bridge implementing [`StaticGuestPlugin`] around any [`GuestPlugin`].
#[derive(Clone, Debug)]
pub struct GuestAdapter<P> {
    id: &'static str,
    plugin: P,
}

impl<P: GuestPlugin> GuestAdapter<P> {
    /// Wraps `plugin` under canonical `[scripts.<id>]` identifier `id`.
    #[must_use]
    pub const fn new(id: &'static str, plugin: P) -> Self {
        Self { id, plugin }
    }

    /// Borrows the wrapped [`GuestPlugin`] instance.
    #[must_use]
    pub const fn inner(&self) -> &P {
        &self.plugin
    }

    /// Mutably borrows the wrapped [`GuestPlugin`] instance.
    pub fn inner_mut(&mut self) -> &mut P {
        &mut self.plugin
    }

    /// Unwraps the inner [`GuestPlugin`] instance.
    #[must_use]
    pub fn into_inner(self) -> P {
        self.plugin
    }
}

impl<P: GuestPlugin> StaticGuestPlugin for GuestAdapter<P> {
    fn id(&self) -> &'static str {
        self.id
    }

    fn on_load(&mut self, host: &mut dyn ScriptHostApi, level_id: &str) -> Result<(), ScriptError> {
        let mut guest_host = GuestHost::new(host);
        self.plugin.on_load(&mut guest_host, level_id)
    }

    fn on_tick(
        &mut self,
        host: &mut dyn ScriptHostApi,
        tick: u64,
        dt_ticks: u32,
    ) -> Result<(), ScriptError> {
        let mut guest_host = GuestHost::new(host);
        self.plugin.on_tick(&mut guest_host, tick, dt_ticks)
    }
}

/// Defines a [`StaticGuestPlugin`] adapter around a [`GuestPlugin`] + [`Default`] struct
/// with zero `unsafe` code.
///
/// # Forms
/// - Item form: `define_guest_plugin!(pub MyPluginAdapter, MyPlugin, "my_plugin");` generates a
///   `MyPluginAdapter` struct implementing `Default` and `StaticGuestPlugin`.
/// - Expression form: `define_guest_plugin!(MyPlugin, "my_plugin")` constructs a
///   `GuestAdapter<MyPlugin>` value using `MyPlugin::default()`.
#[macro_export]
macro_rules! define_guest_plugin {
    ($vis:vis $adapter:ident, $plugin:ty, $id:expr $(,)?) => {
        #[derive(::core::fmt::Debug)]
        $vis struct $adapter {
            inner: $crate::GuestAdapter<$plugin>,
        }

        impl $adapter {
            /// Instantiates this plugin adapter using [`Default::default`].
            #[must_use]
            pub fn new() -> Self {
                Self::default()
            }

            /// Boxes this plugin adapter as a trait object for [`aetheria_script::StaticPluginHost`].
            #[must_use]
            pub fn boxed() -> ::std::boxed::Box<dyn $crate::StaticGuestPlugin> {
                ::std::boxed::Box::new(Self::default())
            }

            /// Borrows the underlying [`GuestPlugin`] implementation.
            #[must_use]
            pub const fn inner(&self) -> &$plugin {
                self.inner.inner()
            }

            /// Mutably borrows the underlying [`GuestPlugin`] implementation.
            pub fn inner_mut(&mut self) -> &mut $plugin {
                self.inner.inner_mut()
            }
        }

        impl ::core::default::Default for $adapter {
            fn default() -> Self {
                Self {
                    inner: $crate::GuestAdapter::new(
                        $id,
                        <$plugin as ::core::default::Default>::default(),
                    ),
                }
            }
        }

        impl ::core::convert::From<$plugin> for $adapter {
            fn from(plugin: $plugin) -> Self {
                Self {
                    inner: $crate::GuestAdapter::new($id, plugin),
                }
            }
        }

        impl $crate::StaticGuestPlugin for $adapter {
            fn id(&self) -> &'static str {
                self.inner.id()
            }

            fn on_load(
                &mut self,
                host: &mut dyn $crate::ScriptHostApi,
                level_id: &str,
            ) -> ::core::result::Result<(), $crate::ScriptError> {
                self.inner.on_load(host, level_id)
            }

            fn on_tick(
                &mut self,
                host: &mut dyn $crate::ScriptHostApi,
                tick: u64,
                dt_ticks: u32,
            ) -> ::core::result::Result<(), $crate::ScriptError> {
                self.inner.on_tick(host, tick, dt_ticks)
            }
        }
    };
    ($plugin:ty, $id:expr $(,)?) => {
        $crate::GuestAdapter::<$plugin>::new(
            $id,
            <$plugin as ::core::default::Default>::default(),
        )
    };
}

/// Generates a zero-`unsafe` constructor exporting a boxed [`StaticGuestPlugin`] adapter for a
/// [`GuestPlugin`] + [`Default`] struct.
///
/// # Forms
/// - `export_guest_plugin!(MyPlugin, "my_plugin");` generates `pub fn aetheria_guest_plugin() -> Box<dyn StaticGuestPlugin>`.
/// - `export_guest_plugin!(my_factory_fn, MyPlugin, "my_plugin");` generates `pub fn my_factory_fn() -> Box<dyn StaticGuestPlugin>`.
#[macro_export]
macro_rules! export_guest_plugin {
    ($plugin:ty, $id:expr $(,)?) => {
        $crate::export_guest_plugin!(aetheria_guest_plugin, $plugin, $id);
    };
    ($fn_name:ident, $plugin:ty, $id:expr $(,)?) => {
        /// Instantiates the exported [`aetheria_script::StaticGuestPlugin`] adapter.
        #[must_use]
        pub fn $fn_name() -> ::std::boxed::Box<dyn $crate::StaticGuestPlugin> {
            ::std::boxed::Box::new($crate::GuestAdapter::<$plugin>::new(
                $id,
                <$plugin as ::core::default::Default>::default(),
            ))
        }
    };
}
