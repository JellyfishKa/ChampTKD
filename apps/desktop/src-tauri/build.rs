// Every app command needs its own permission: a window may call only what its capability in
// `capabilities/` allows. Keep this list as `commands::COMMANDS` (a test holds them together).
const COMMANDS: &[&str] = &[
    "get_settings",
    "get_board_settings",
    "set_language",
    "log_ui_error",
    "app_version",
    "tournament_open",
    "start_training_tournament",
    "mat_command",
    "get_operator_view",
    "get_call_sheet",
    "get_bout_protocol",
    "get_board_view",
    "list_monitors",
    "choose_board_monitor",
    "show_board_preview",
    "equipment_status",
    "set_equipment_picture",
    "simulate_handset",
    "set_port_override",
    "finish_equipment_check",
    "test_sound",
];

fn main() {
    tauri_build::try_build(
        tauri_build::Attributes::new()
            .app_manifest(tauri_build::AppManifest::new().commands(COMMANDS)),
    )
    .expect("failed to run the tauri build script");
}
