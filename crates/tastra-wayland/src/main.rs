// SPDX-License-Identifier: GPL-3.0-or-later

use std::process::ExitCode;

fn main() -> ExitCode {
    tastra_wayland::kwin::watch_for_termination();
    // KWin starts its virtual keyboard with the connection in WAYLAND_SOCKET.
    let result = wayland_client::Connection::connect_to_env()
        .map_err(|error| format!("no Wayland compositor: {error}").into())
        .and_then(tastra_wayland::kwin::run);
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("tastra: {error}");
            ExitCode::FAILURE
        }
    }
}
