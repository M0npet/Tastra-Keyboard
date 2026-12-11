// SPDX-License-Identifier: GPL-3.0-or-later

//! Tastra on Wayland. One module per kind of compositor; `kwin` speaks
//! `zwp_input_method_v1` and `zwp_input_panel_v1`.

mod datacontrol;
pub mod fakeinput;
pub mod kwin;
mod shm;
mod sound;
