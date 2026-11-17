use crate::secretary_excel::{BOARD_BREAKING, STRIKE_POWER};
use rust_xlsxwriter::{
    ConditionalFormatFormula, DataValidation, DataValidationRule, Format, Formula, Worksheet,
    XlsxError,
};

const FIRST: u32 = 6;
const LAST: u32 = 1005;

pub(crate) fn write(sheet: &mut Worksheet) -> Result<(), XlsxError> {
    write_profile(sheet, false)
}

pub(crate) fn write_profile(sheet: &mut Worksheet, saransk: bool) -> Result<(), XlsxError> {
    sheet.set_name("Заявка")?;
    sheet.set_freeze_panes(FIRST, 1)?;
    sheet.set_formula_result_default("");
    let title = Format::new().set_bold().set_font_size(18);
    let header = Format::new()
        .set_bold()
        .set_text_wrap()
        .set_background_color(0x204265)
        .set_font_color(0xFFFFFF);
    let input = Format::new().set_background_color(0xEAF4FF);
    let issue = Format::new()
        .set_background_color(0xFFE1E1)
        .set_font_color(0x8B1515);
    sheet.merge_range(0, 0, 0, 12, "Заявка ChampTKD — команда", &title)?;
    sheet.merge_range(1, 0, 1, 12, "Вставляйте данные только в A–L. В каждой строке укажите клуб и тренера. Последний столбец заполняется сам.", &Format::new())?;
    sheet.write_string(2, 0, "Регион")?;
    sheet.write_blank(2, 1, &input)?;
    if saransk {
        sheet.merge_range(2, 3, 2, 8, crate::saransk_signup::PROFILE, &title)?;
        sheet.add_conditional_format(
            FIRST,
            8,
            LAST,
            8,
            &ConditionalFormatFormula::new()
                .set_rule(&Formula::new(format!(
                    "ISNUMBER(SEARCH(\"{}\",M7))",
                    crate::saransk_signup::MISMATCH
                )))
                .set_format(issue.clone()),
        )?;
    }
    sheet.merge_range(3, 0, 3, 12, "Пол — М или Ж; дата — 15.04.2014; дисциплина — Да или пусто; категория для масоги — до 45 кг или свыше 45 кг.", &Format::new())?;
    sheet.write_formula(
        4,
        0,
        "=IF(LEN(TRIM(B3))=0,\"Укажите регион\",\"Регион указан\")",
    )?;
    sheet.merge_range(4, 1, 4, 3, "", &Format::new())?;
    sheet.write_formula(
        4,
        1,
        "=\"Строк с ошибками: \"&SUMPRODUCT(--(LEN(M7:M1006)>0))",
    )?;
    sheet.set_row_height(5, 32)?;
    let columns = [
        ("ФИО", 32),
        ("Пол", 8),
        ("Дата рождения", 15),
        ("Гуп/дан", 13),
        ("Туль", 8),
        ("Масоги", 9),
        (STRIKE_POWER, 13),
        ("Спецтехника", 14),
        ("Весовая категория", 19),
        ("Клуб", 22),
        ("Тренер", 32),
        (BOARD_BREAKING, 18),
        ("Что исправить", 45),
    ];
    for (index, (label, width)) in columns.into_iter().enumerate() {
        sheet.write_string_with_format(5, index as u16, label, &header)?;
        sheet.set_column_width(index as u16, width)?;
    }
    sheet.set_column_format(2, &Format::new().set_num_format("dd.mm.yyyy"))?;
    sheet.set_column_format(12, &Format::new().set_text_wrap())?;
    let ranks: Vec<_> = (1..=10)
        .map(|n| format!("{n} гуп"))
        .chain((1..=9).map(|n| format!("{n} дан")))
        .collect();
    sheet.add_data_validation(
        FIRST,
        1,
        LAST,
        1,
        &DataValidation::new().allow_list_strings(&["М", "Ж"])?,
    )?;
    sheet.add_data_validation(
        FIRST,
        2,
        LAST,
        2,
        &DataValidation::new().allow_date_formula(DataValidationRule::Between(
            Formula::new("DATE(1900,1,1)"),
            Formula::new("TODAY()"),
        )),
    )?;
    sheet.add_data_validation(
        FIRST,
        3,
        LAST,
        3,
        &DataValidation::new().allow_list_strings(&ranks)?,
    )?;
    sheet.add_data_validation(
        FIRST,
        4,
        LAST,
        7,
        &DataValidation::new().allow_list_strings(&["Да"])?,
    )?;
    sheet.add_data_validation(
        FIRST,
        11,
        LAST,
        11,
        &DataValidation::new().allow_list_strings(&["Да"])?,
    )?;
    sheet.add_conditional_format(
        2,
        1,
        2,
        1,
        &ConditionalFormatFormula::new()
            .set_rule("LEN(TRIM(B3))=0")
            .set_format(issue.clone()),
    )?;
    sheet.add_conditional_format(
        FIRST,
        12,
        LAST,
        12,
        &ConditionalFormatFormula::new()
            .set_rule("LEN(M7)>0")
            .set_format(issue),
    )?;
    for row in FIRST..=LAST {
        let r = row + 1;
        let valid_ranks = ranks
            .iter()
            .map(|rank| format!("D{r}=\"{rank}\""))
            .collect::<Vec<_>>()
            .join(",");
        let category_matches = |prefix: &str, start: u8| {
            let kilos = format!("VALUE(MID(I{r},{start},LEN(I{r})-{start}-2))");
            format!("IFERROR(AND({kilos}>=1,{kilos}<=300,I{r}=\"{prefix} \"&INT({kilos})&\" кг\"),FALSE)")
        };
        let weight = format!(
            "OR({},{})",
            category_matches("до", 4),
            category_matches("свыше", 7)
        );
        let mut issues = vec![
            (format!("LEN(TRIM(A{r}))=0"), "Укажите ФИО"),
            (format!("AND(B{r}<>\"М\",B{r}<>\"Ж\")"), "Выберите пол"),
            (format!("IFERROR(OR(NOT(ISNUMBER(C{r})),C{r}<1,C{r}=60,C{r}>TODAY(),C{r}<>INT(C{r})),TRUE)"), "Проверьте дату рождения"),
            (format!("NOT(OR({valid_ranks}))"), "Выберите гуп или дан"),
            (format!("COUNTIF(E{r}:H{r},\"Да\")+COUNTIF(L{r},\"Да\")=0"), "Отметьте дисциплину"),
            (format!("OR(COUNTA(E{r}:H{r})>COUNTIF(E{r}:H{r},\"Да\"),AND(L{r}<>\"\",L{r}<>\"Да\"))"), "В дисциплинах ставьте «Да»"),
            (format!("OR(AND(F{r}=\"Да\",I{r}=\"\"),AND(I{r}<>\"\",NOT({weight})))"), "Проверьте весовую категорию"),
            (format!("LEN(TRIM(J{r}))=0"), "Укажите клуб"),
            (format!("LEN(TRIM(K{r}))=0"), "Укажите тренера"),
        ];
        if saransk {
            let allowed = crate::saransk_signup::excel_allowed(r);
            issues.push((
                format!("AND(F{r}=\"Да\",{weight},OR(B{r}=\"М\",B{r}=\"Ж\"),ISNUMBER(C{r}),OR({valid_ranks}),NOT({allowed}))"),
                crate::saransk_signup::MISMATCH,
            ));
        }
        let checks = issues
            .into_iter()
            .map(|(condition, message)| format!("IF({condition},\"{message}. \",\"\")"))
            .collect::<Vec<_>>()
            .join("&");
        sheet.write_formula(
            row,
            12,
            Formula::new(format!("=IFERROR(IF(COUNTA(A{r}:L{r})=0,\"\",{checks}),\"Удалите ошибку Excel из строки\")")),
        )?;
    }
    Ok(())
}
