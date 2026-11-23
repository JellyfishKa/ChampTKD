// Every app command needs its own permission: a window may call only what its capability in
// `capabilities/` allows. Keep this list as `commands::COMMANDS` (a test holds them together).
const COMMANDS: &[&str] = &[
    "get_settings",
    "get_board_settings",
    "set_language",
    "log_ui_error",
    "set_secretary_unsaved",
    "app_version",
    "tournament_open",
    "start_training_tournament",
    "secretary_preview",
    "secretary_prepare",
    "secretary_has_prepared",
    "secretary_open_mat",
    "start_lan_host",
    "join_lan_mat",
    "sync_lan_results",
    "host_category_overview",
    "host_assign_category",
    "host_cancel_category_assignment",
    "secretary_load",
    "secretary_open_tournament",
    "secretary_save_plan",
    "secretary_edit_bracket",
    "mat_bracket_editor",
    "mat_edit_bracket",
    "secretary_register_late_entry",
    "secretary_mandate",
    "secretary_correct_entry",
    "secretary_import_xlsx",
    "preview_secretary_workbook",
    "import_mapped_secretary_workbook",
    "secretary_export_xlsx",
    "secretary_export_bracket_png",
    "secretary_print_brackets",
    "secretary_export_vk_coach",
    "secretary_export_protocol",
    "secretary_registered_workbooks",
    "secretary_call_sheet",
    "secretary_results",
    "secretary_statistics",
    "secretary_export_tournament",
    "mat_command",
    "get_operator_view",
    "get_call_sheet",
    "get_bout_protocol",
    "get_board_view",
    "list_monitors",
    "choose_board_monitor",
    "set_winner_display",
    "show_board_preview",
    "equipment_status",
    "set_equipment_picture",
    "simulate_handset",
    "set_port_override",
    "finish_equipment_check",
    "test_sound",
];

fn main() {
    // Windows embeds icon.ico into resource.lib; Tauri does not track icon changes here.
    println!("cargo:rerun-if-changed=icons");
    tauri_build::try_build(
        tauri_build::Attributes::new()
            .app_manifest(tauri_build::AppManifest::new().commands(COMMANDS)),
    )
    .expect("failed to run the tauri build script");
}
