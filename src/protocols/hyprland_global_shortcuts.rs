//! hyprland-global-shortcuts-v1: a client registers named shortcuts, and the compositor tells it
//! when one is triggered. Here the `global-shortcut` action triggers them.

use smithay::reexports::wayland_server::backend::ClientId;
use smithay::reexports::wayland_server::{
    Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource,
};

use super::raw::hyprland_global_shortcuts::v1::server::hyprland_global_shortcut_v1::{
    self, HyprlandGlobalShortcutV1,
};
use super::raw::hyprland_global_shortcuts::v1::server::hyprland_global_shortcuts_manager_v1::{
    self, HyprlandGlobalShortcutsManagerV1,
};
use crate::utils::get_monotonic_time;

const VERSION: u32 = 1;

#[derive(Default)]
pub struct GlobalShortcutsManagerState {
    shortcuts: Vec<HyprlandGlobalShortcutV1>,
}

pub struct GlobalShortcutsManagerGlobalData {
    filter: Box<dyn for<'c> Fn(&'c Client) -> bool + Send + Sync>,
}

pub struct GlobalShortcutData {
    app_id: String,
    id: String,
}

pub trait GlobalShortcutsHandler {
    fn global_shortcuts_state(&mut self) -> &mut GlobalShortcutsManagerState;
}

impl GlobalShortcutsManagerState {
    pub fn new<D, F>(display: &DisplayHandle, filter: F) -> Self
    where
        D: GlobalDispatch<HyprlandGlobalShortcutsManagerV1, GlobalShortcutsManagerGlobalData>,
        D: Dispatch<HyprlandGlobalShortcutsManagerV1, ()>,
        D: Dispatch<HyprlandGlobalShortcutV1, GlobalShortcutData>,
        D: GlobalShortcutsHandler,
        D: 'static,
        F: for<'c> Fn(&'c Client) -> bool + Send + Sync + 'static,
    {
        let global_data = GlobalShortcutsManagerGlobalData {
            filter: Box::new(filter),
        };
        display.create_global::<D, HyprlandGlobalShortcutsManagerV1, _>(VERSION, global_data);

        Self::default()
    }

    fn is_taken(&self, app_id: &str, id: &str) -> bool {
        self.shortcuts.iter().any(|shortcut| {
            shortcut
                .data::<GlobalShortcutData>()
                .is_some_and(|data| data.app_id == app_id && data.id == id)
        })
    }

    /// Presses and releases the shortcut named `app_id:id`, or `id` of any app.
    ///
    /// Returns whether a client has registered it.
    pub fn trigger(&self, name: &str) -> bool {
        let (app_id, id) = match name.split_once(':') {
            Some((app_id, id)) => (Some(app_id), id),
            None => (None, name),
        };

        let time = get_monotonic_time();
        let secs = time.as_secs();
        let (hi, lo, nsec) = ((secs >> 32) as u32, secs as u32, time.subsec_nanos());

        let mut found = false;
        for shortcut in &self.shortcuts {
            let Some(data) = shortcut.data::<GlobalShortcutData>() else {
                continue;
            };
            if data.id != id || app_id.is_some_and(|app_id| data.app_id != app_id) {
                continue;
            }

            shortcut.pressed(hi, lo, nsec);
            shortcut.released(hi, lo, nsec);
            found = true;
        }
        found
    }
}

impl<D> GlobalDispatch<HyprlandGlobalShortcutsManagerV1, GlobalShortcutsManagerGlobalData, D>
    for GlobalShortcutsManagerState
where
    D: GlobalDispatch<HyprlandGlobalShortcutsManagerV1, GlobalShortcutsManagerGlobalData>,
    D: Dispatch<HyprlandGlobalShortcutsManagerV1, ()>,
    D: Dispatch<HyprlandGlobalShortcutV1, GlobalShortcutData>,
    D: GlobalShortcutsHandler,
    D: 'static,
{
    fn bind(
        _state: &mut D,
        _handle: &DisplayHandle,
        _client: &Client,
        manager: New<HyprlandGlobalShortcutsManagerV1>,
        _manager_state: &GlobalShortcutsManagerGlobalData,
        data_init: &mut DataInit<'_, D>,
    ) {
        data_init.init(manager, ());
    }

    fn can_view(client: Client, global_data: &GlobalShortcutsManagerGlobalData) -> bool {
        (global_data.filter)(&client)
    }
}

impl<D> Dispatch<HyprlandGlobalShortcutsManagerV1, (), D> for GlobalShortcutsManagerState
where
    D: Dispatch<HyprlandGlobalShortcutsManagerV1, ()>,
    D: Dispatch<HyprlandGlobalShortcutV1, GlobalShortcutData>,
    D: GlobalShortcutsHandler,
    D: 'static,
{
    fn request(
        state: &mut D,
        _client: &Client,
        resource: &HyprlandGlobalShortcutsManagerV1,
        request: <HyprlandGlobalShortcutsManagerV1 as Resource>::Request,
        _data: &(),
        _dhandle: &DisplayHandle,
        data_init: &mut DataInit<'_, D>,
    ) {
        match request {
            hyprland_global_shortcuts_manager_v1::Request::RegisterShortcut {
                shortcut,
                id,
                app_id,
                description: _,
                trigger_description: _,
            } => {
                let taken = state.global_shortcuts_state().is_taken(&app_id, &id);
                let shortcut = data_init.init(shortcut, GlobalShortcutData { app_id, id });
                if taken {
                    resource.post_error(
                        hyprland_global_shortcuts_manager_v1::Error::AlreadyTaken,
                        "this app_id and id are already registered",
                    );
                    return;
                }
                state.global_shortcuts_state().shortcuts.push(shortcut);
            }
            hyprland_global_shortcuts_manager_v1::Request::Destroy => (),
        }
    }
}

impl<D> Dispatch<HyprlandGlobalShortcutV1, GlobalShortcutData, D> for GlobalShortcutsManagerState
where
    D: Dispatch<HyprlandGlobalShortcutV1, GlobalShortcutData>,
    D: GlobalShortcutsHandler,
    D: 'static,
{
    fn request(
        _state: &mut D,
        _client: &Client,
        _resource: &HyprlandGlobalShortcutV1,
        request: <HyprlandGlobalShortcutV1 as Resource>::Request,
        _data: &GlobalShortcutData,
        _dhandle: &DisplayHandle,
        _data_init: &mut DataInit<'_, D>,
    ) {
        match request {
            hyprland_global_shortcut_v1::Request::Destroy => (),
        }
    }

    fn destroyed(
        state: &mut D,
        _client: ClientId,
        resource: &HyprlandGlobalShortcutV1,
        _data: &GlobalShortcutData,
    ) {
        state
            .global_shortcuts_state()
            .shortcuts
            .retain(|shortcut| shortcut != resource);
    }
}

#[macro_export]
macro_rules! delegate_hyprland_global_shortcuts {
    ($(@<$( $lt:tt $( : $clt:tt $(+ $dlt:tt )* )? ),+>)? $ty: ty) => {
        smithay::reexports::wayland_server::delegate_global_dispatch!($(@< $( $lt $( : $clt $(+ $dlt )* )? ),+ >)? $ty: [
            $crate::protocols::raw::hyprland_global_shortcuts::v1::server::hyprland_global_shortcuts_manager_v1::HyprlandGlobalShortcutsManagerV1: $crate::protocols::hyprland_global_shortcuts::GlobalShortcutsManagerGlobalData
        ] => $crate::protocols::hyprland_global_shortcuts::GlobalShortcutsManagerState);

        smithay::reexports::wayland_server::delegate_dispatch!($(@< $( $lt $( : $clt $(+ $dlt )* )? ),+ >)? $ty: [
            $crate::protocols::raw::hyprland_global_shortcuts::v1::server::hyprland_global_shortcuts_manager_v1::HyprlandGlobalShortcutsManagerV1: ()
        ] => $crate::protocols::hyprland_global_shortcuts::GlobalShortcutsManagerState);

        smithay::reexports::wayland_server::delegate_dispatch!($(@< $( $lt $( : $clt $(+ $dlt )* )? ),+ >)? $ty: [
            $crate::protocols::raw::hyprland_global_shortcuts::v1::server::hyprland_global_shortcut_v1::HyprlandGlobalShortcutV1: $crate::protocols::hyprland_global_shortcuts::GlobalShortcutData
        ] => $crate::protocols::hyprland_global_shortcuts::GlobalShortcutsManagerState);
    };
}
