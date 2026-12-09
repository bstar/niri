//! hyprland-focus-grab-v1: a client limits input focus to a set of its surfaces, and is told when
//! the user clicks elsewhere. Shells use it to dismiss their popups.

use std::sync::Mutex;

use smithay::reexports::wayland_server::backend::ClientId;
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::reexports::wayland_server::{
    Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource,
};
use smithay::wayland::compositor::get_parent;

use super::raw::hyprland_focus_grab::v1::server::hyprland_focus_grab_manager_v1::{
    self, HyprlandFocusGrabManagerV1,
};
use super::raw::hyprland_focus_grab::v1::server::hyprland_focus_grab_v1::{
    self, HyprlandFocusGrabV1,
};

const VERSION: u32 = 1;

#[derive(Default)]
pub struct FocusGrabManagerState {
    active: Option<ActiveGrab>,
}

struct ActiveGrab {
    grab: HyprlandFocusGrabV1,
    surfaces: Vec<WlSurface>,
    /// The surface that has the keyboard focus.
    focus: WlSurface,
}

pub struct FocusGrabManagerGlobalData {
    filter: Box<dyn for<'c> Fn(&'c Client) -> bool + Send + Sync>,
}

/// The whitelist of one grab object.
#[derive(Default)]
pub struct FocusGrabData {
    inner: Mutex<FocusGrabSurfaces>,
}

#[derive(Default)]
struct FocusGrabSurfaces {
    pending: Vec<WlSurface>,
    committed: Vec<WlSurface>,
}

pub trait FocusGrabHandler {
    fn focus_grab_state(&mut self) -> &mut FocusGrabManagerState;
    /// The surface that has the keyboard focus now; a grab that whitelists it leaves it there.
    fn focus_grab_current_focus(&self) -> Option<WlSurface>;
}

impl FocusGrabManagerState {
    pub fn new<D, F>(display: &DisplayHandle, filter: F) -> Self
    where
        D: GlobalDispatch<HyprlandFocusGrabManagerV1, FocusGrabManagerGlobalData>,
        D: Dispatch<HyprlandFocusGrabManagerV1, ()>,
        D: Dispatch<HyprlandFocusGrabV1, FocusGrabData>,
        D: FocusGrabHandler,
        D: 'static,
        F: for<'c> Fn(&'c Client) -> bool + Send + Sync + 'static,
    {
        let global_data = FocusGrabManagerGlobalData {
            filter: Box::new(filter),
        };
        display.create_global::<D, HyprlandFocusGrabManagerV1, _>(VERSION, global_data);

        Self::default()
    }

    pub fn is_active(&self) -> bool {
        self.active.is_some()
    }

    /// The whitelisted surface that `surface` is, or is a subsurface of.
    fn whitelisted(&self, surface: &WlSurface) -> Option<&WlSurface> {
        let active = self.active.as_ref()?;

        let mut surface = surface.clone();
        loop {
            if let Some(found) = active.surfaces.iter().find(|s| **s == surface) {
                return Some(found);
            }
            surface = get_parent(&surface)?;
        }
    }

    /// Whether input on this surface leaves the grab in place.
    pub fn accepts(&self, surface: &WlSurface) -> bool {
        self.whitelisted(surface).is_some()
    }

    /// The surface that the grab keeps the keyboard focus on.
    pub fn focus(&self) -> Option<&WlSurface> {
        self.active.as_ref().map(|active| &active.focus)
    }

    /// Moves the keyboard focus to a whitelisted surface, such as the one that was clicked.
    pub fn set_focus(&mut self, surface: &WlSurface) {
        if let Some(found) = self.whitelisted(surface).cloned() {
            if let Some(active) = &mut self.active {
                active.focus = found;
            }
        }
    }

    /// Ends the active grab and tells its client.
    pub fn clear(&mut self) {
        let Some(active) = self.active.take() else {
            return;
        };

        if let Some(data) = active.grab.data::<FocusGrabData>() {
            let mut inner = data.inner.lock().unwrap();
            inner.pending.clear();
            inner.committed.clear();
        }
        active.grab.cleared();
    }

    /// Drops the surfaces that are gone; a grab that is left with none ends.
    pub fn refresh(&mut self) {
        let Some(active) = &mut self.active else {
            return;
        };

        if active.surfaces.iter().all(|surface| surface.is_alive()) {
            return;
        }

        active.surfaces.retain(|surface| surface.is_alive());
        if let Some(data) = active.grab.data::<FocusGrabData>() {
            let mut inner = data.inner.lock().unwrap();
            inner.pending.retain(|surface| surface.is_alive());
            inner.committed.retain(|surface| surface.is_alive());
        }

        match active.surfaces.first() {
            Some(first) => {
                if !active.focus.is_alive() {
                    active.focus = first.clone();
                }
            }
            None => self.clear(),
        }
    }

    fn commit(&mut self, grab: &HyprlandFocusGrabV1, current_focus: Option<&WlSurface>) {
        let Some(data) = grab.data::<FocusGrabData>() else {
            return;
        };
        let surfaces = {
            let mut inner = data.inner.lock().unwrap();
            inner.pending.retain(|surface| surface.is_alive());
            inner.committed = inner.pending.clone();
            inner.committed.clone()
        };

        let is_active = self.active.as_ref().is_some_and(|a| a.grab == *grab);

        let Some(first) = surfaces.first().cloned() else {
            // A grab whose whitelist was emptied becomes inert.
            if is_active {
                self.clear();
            }
            return;
        };

        // Keep the keyboard where it is when that surface is whitelisted.
        let previous = if is_active {
            self.active.as_ref().map(|active| active.focus.clone())
        } else {
            current_focus.cloned()
        };
        let focus = previous
            .filter(|surface| surfaces.contains(surface))
            .unwrap_or(first);

        if !is_active {
            // One grab at a time: a new one ends the one before it.
            self.clear();
        }

        self.active = Some(ActiveGrab {
            grab: grab.clone(),
            surfaces,
            focus,
        });
    }

    fn destroyed(&mut self, grab: &HyprlandFocusGrabV1) {
        if self.active.as_ref().is_some_and(|a| a.grab == *grab) {
            self.active = None;
        }
    }
}

impl<D> GlobalDispatch<HyprlandFocusGrabManagerV1, FocusGrabManagerGlobalData, D>
    for FocusGrabManagerState
where
    D: GlobalDispatch<HyprlandFocusGrabManagerV1, FocusGrabManagerGlobalData>,
    D: Dispatch<HyprlandFocusGrabManagerV1, ()>,
    D: Dispatch<HyprlandFocusGrabV1, FocusGrabData>,
    D: FocusGrabHandler,
    D: 'static,
{
    fn bind(
        _state: &mut D,
        _handle: &DisplayHandle,
        _client: &Client,
        manager: New<HyprlandFocusGrabManagerV1>,
        _manager_state: &FocusGrabManagerGlobalData,
        data_init: &mut DataInit<'_, D>,
    ) {
        data_init.init(manager, ());
    }

    fn can_view(client: Client, global_data: &FocusGrabManagerGlobalData) -> bool {
        (global_data.filter)(&client)
    }
}

impl<D> Dispatch<HyprlandFocusGrabManagerV1, (), D> for FocusGrabManagerState
where
    D: Dispatch<HyprlandFocusGrabManagerV1, ()>,
    D: Dispatch<HyprlandFocusGrabV1, FocusGrabData>,
    D: FocusGrabHandler,
    D: 'static,
{
    fn request(
        _state: &mut D,
        _client: &Client,
        _resource: &HyprlandFocusGrabManagerV1,
        request: <HyprlandFocusGrabManagerV1 as Resource>::Request,
        _data: &(),
        _dhandle: &DisplayHandle,
        data_init: &mut DataInit<'_, D>,
    ) {
        match request {
            hyprland_focus_grab_manager_v1::Request::CreateGrab { grab } => {
                data_init.init(grab, FocusGrabData::default());
            }
            hyprland_focus_grab_manager_v1::Request::Destroy => (),
        }
    }
}

impl<D> Dispatch<HyprlandFocusGrabV1, FocusGrabData, D> for FocusGrabManagerState
where
    D: Dispatch<HyprlandFocusGrabV1, FocusGrabData>,
    D: FocusGrabHandler,
    D: 'static,
{
    fn request(
        state: &mut D,
        _client: &Client,
        resource: &HyprlandFocusGrabV1,
        request: <HyprlandFocusGrabV1 as Resource>::Request,
        data: &FocusGrabData,
        _dhandle: &DisplayHandle,
        _data_init: &mut DataInit<'_, D>,
    ) {
        match request {
            hyprland_focus_grab_v1::Request::AddSurface { surface } => {
                let mut inner = data.inner.lock().unwrap();
                if !inner.pending.contains(&surface) {
                    inner.pending.push(surface);
                }
            }
            hyprland_focus_grab_v1::Request::RemoveSurface { surface } => {
                data.inner.lock().unwrap().pending.retain(|s| *s != surface);
            }
            hyprland_focus_grab_v1::Request::Commit => {
                let current = state.focus_grab_current_focus();
                state.focus_grab_state().commit(resource, current.as_ref());
            }
            hyprland_focus_grab_v1::Request::Destroy => {
                state.focus_grab_state().destroyed(resource);
            }
        }
    }

    fn destroyed(
        state: &mut D,
        _client: ClientId,
        resource: &HyprlandFocusGrabV1,
        _data: &FocusGrabData,
    ) {
        state.focus_grab_state().destroyed(resource);
    }
}

#[macro_export]
macro_rules! delegate_hyprland_focus_grab {
    ($(@<$( $lt:tt $( : $clt:tt $(+ $dlt:tt )* )? ),+>)? $ty: ty) => {
        smithay::reexports::wayland_server::delegate_global_dispatch!($(@< $( $lt $( : $clt $(+ $dlt )* )? ),+ >)? $ty: [
            $crate::protocols::raw::hyprland_focus_grab::v1::server::hyprland_focus_grab_manager_v1::HyprlandFocusGrabManagerV1: $crate::protocols::hyprland_focus_grab::FocusGrabManagerGlobalData
        ] => $crate::protocols::hyprland_focus_grab::FocusGrabManagerState);

        smithay::reexports::wayland_server::delegate_dispatch!($(@< $( $lt $( : $clt $(+ $dlt )* )? ),+ >)? $ty: [
            $crate::protocols::raw::hyprland_focus_grab::v1::server::hyprland_focus_grab_manager_v1::HyprlandFocusGrabManagerV1: ()
        ] => $crate::protocols::hyprland_focus_grab::FocusGrabManagerState);

        smithay::reexports::wayland_server::delegate_dispatch!($(@< $( $lt $( : $clt $(+ $dlt )* )? ),+ >)? $ty: [
            $crate::protocols::raw::hyprland_focus_grab::v1::server::hyprland_focus_grab_v1::HyprlandFocusGrabV1: $crate::protocols::hyprland_focus_grab::FocusGrabData
        ] => $crate::protocols::hyprland_focus_grab::FocusGrabManagerState);
    };
}
