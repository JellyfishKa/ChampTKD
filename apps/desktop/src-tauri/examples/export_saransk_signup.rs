use champtkd_desktop::secretary_excel::export_saransk_signup;
fn main() {
    let path = std::env::args_os().nth(1).expect("output .xlsx path");
    export_saransk_signup(std::path::Path::new(&path)).expect("save Saransk workbook");
}
