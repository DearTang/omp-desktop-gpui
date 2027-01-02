use super::*;

#[cfg(test)]
mod form_tests {
    use super::*;
    #[test]
    pub(crate) fn legacy_ask_form_submits_single_choice_as_string_and_multi_as_array() {
        let (fields, error) = parse_form_html("<form><fieldset><legend>数据库</legend><label><input type='radio' name='database' value='PostgreSQL' checked> PostgreSQL</label><label><input type='radio' name='database' value='SQLite'> SQLite</label></fieldset><fieldset><legend>能力</legend><label><input type='checkbox' name='capabilities' value='cache'> 缓存</label><label><input type='checkbox' name='capabilities' value='queue' checked> 队列</label></fieldset></form>");
        assert!(error.is_none());
        assert_eq!(fields.len(), 2);
        assert!(!fields[0].multiple);
        assert!(fields[1].multiple);
        let single = FormChoiceState::new(&fields[0]);
        single.single.set(1);
        assert_eq!(
            form_choice_value(&fields[0], &single),
            serde_json::Value::String("PostgreSQL".into())
        );
        let multi = FormChoiceState::new(&fields[1]);
        assert_eq!(
            form_choice_value(&fields[1], &multi),
            serde_json::json!(["queue"])
        );
    }

    #[test]
    pub(crate) fn parses_text_textarea_hidden_and_select_values() {
        let (fields, error) = parse_form_html("<form><label>目标</label><input name='goal' value='ship'><textarea name='notes'>a&amp;b</textarea><input type='hidden' name='id' value='42'><select name='mode'><option value='fast'>快速</option><option value='safe' selected>安全</option></select></form>");
        assert!(error.is_none());
        assert_eq!(fields.len(), 4);
        assert_eq!(fields[0].value, "ship");
        assert_eq!(fields[1].value, "a&b");
        assert!(fields[1].multiline);
        assert!(fields[2].hidden);
        assert_eq!(fields[2].value, "42");
        assert_eq!(fields[3].options[1].value, "safe");
        assert!(fields[3].options[1].checked);
    }
    #[test]
    pub(crate) fn radio_group_and_checkbox_array_keep_values() {
        let (fields, _) = parse_form_html("<input type='radio' name='mode' value='a' checked><input type='radio' name='mode' value='b'><input type='checkbox' name='tags' value='x' checked><input type='checkbox' name='tags' value='y' checked>");
        assert_eq!(fields.len(), 2);
        assert_eq!(fields[0].options.len(), 2);
        assert!(fields[0].options[0].checked);
        assert!(!fields[0].multiple);
        assert!(fields[1].multiple);
        assert_eq!(
            fields[1]
                .options
                .iter()
                .filter(|option| option.checked)
                .count(),
            2
        );
    }
    #[test]
    pub(crate) fn select_multiple_and_disabled_default() {
        let (fields, _) = parse_form_html("<select name='mode'><option disabled>禁用</option><option value='a'>A</option></select><select name='tags' multiple><option value='x' selected>X</option><option value='y'>Y</option></select>");
        assert!(fields[0].options[1].checked);
        assert!(!fields[0].options[0].checked);
        assert!(fields[1].multiple);
    }
    #[test]
    pub(crate) fn unsupported_file_and_password_are_never_submitted() {
        let (fields, _) = parse_form_html("<input type='file' name='upload'><input type='password' name='password'><input type='submit' name='send'>");
        assert_eq!(fields.len(), 2);
        assert!(fields
            .iter()
            .all(|field| field.kind == FormKind::Unsupported));
    }
    #[test]
    pub(crate) fn malformed_and_oversized_html_do_not_panic() {
        assert!(parse_form_html("<input name='x' value='unterminated")
            .1
            .is_some());
        let (fields, error) = parse_form_html(&format!(
            "<input name='x' value='{}'>",
            "a".repeat(FORM_HTML_MAX)
        ));
        assert!(fields.is_empty());
        assert!(error.unwrap().contains("512"));
        let (_, error) = parse_form_html(&"<div>".repeat(FORM_DEPTH_MAX + 1));
        assert!(error.is_some());
        let (_, error) = parse_form_html(&"<input name='x'>".repeat(FORM_TAGS_MAX + 1));
        assert!(error.is_some());
    }
    #[test]
    pub(crate) fn labels_entities_and_other_are_preserved() {
        let (fields, _) = parse_form_html("<label> A &amp; <span>B</span> </label><input name='x' value='&quot;q&quot;'><input type='radio' name='choice' value='a'><input type='radio' name='choice' value='b'>");
        assert_eq!(fields[0].label, "A & B");
        assert_eq!(fields[0].value, "\"q\"");
        assert!(fields[1].other);
    }
    #[test]
    pub(crate) fn text_values_and_hidden_defaults_match_web_contract() {
        let (fields, _) = parse_form_html("<input type='number' name='count' value='2'><textarea name='notes'>hello</textarea><input type='hidden' name='id' value='42'>");
        assert_eq!(form_text_value(&fields[0], "2"), serde_json::json!(2));
        assert_eq!(
            form_text_value(&fields[1], "hello"),
            serde_json::json!("hello")
        );
        assert!(fields[2].hidden);
        assert_eq!(fields[2].value, "42");
    }
    #[test]
    pub(crate) fn choice_values_match_web_contract() {
        let (fields, _) = parse_form_html("<input type='radio' name='mode' value='a' checked><input type='radio' name='mode' value='b'><input type='checkbox' name='tags' value='x' checked><input type='checkbox' name='tags' value='y'>");
        let mut radio = FormChoiceState::new(&fields[0]);
        radio.single.set(2);
        radio.custom.get_mut().push_str("自定义");
        assert_eq!(
            form_choice_value(&fields[0], &radio),
            serde_json::json!("自定义")
        );
        let mut check = FormChoiceState::new(&fields[1]);
        check.multi.get_mut().push(1);
        check.custom.get_mut().push_str("extra");
        assert_eq!(
            form_choice_value(&fields[1], &check),
            serde_json::json!(["x", "y", "extra"])
        );
        let empty = FormChoiceState::new(&fields[1]);
        assert_eq!(
            form_choice_value(&fields[1], &empty),
            serde_json::json!(["x"])
        );
    }
}
#[cfg(test)]
mod approval_tests {
    use super::*;
    #[test]
    pub(crate) fn dialog_title_stays_single_line_and_truncates_long_text() {
        let title = "允许修改项目外文件「g:/tmp/strip-usage-dialog.mjs」？";
        assert_eq!(single_line_dialog_title(title, 80), title);
        let truncated = single_line_dialog_title(title, 20);
        assert!(truncated.ends_with('…'));
        assert!(truncated.chars().count() <= 21);
        assert!(!single_line_dialog_title("第一行\n第二行", 80).contains('\n'));
    }
    pub(crate) fn ask_input() -> serde_json::Value {
        serde_json::json!({"questions": [{"id": "one", "question": "方向？", "help": "选一个", "options": [{"label": "左"}, "右"]}, {"id": "two", "question": "功能？", "multi": true, "options": ["A", "B"]}]})
    }
    #[test]
    pub(crate) fn cancellation_payloads_match_every_contract() {
        for method in ["confirm", "select", "input", "editor", "ask", "form"] {
            assert_eq!(
                approval_cancel_fields(method),
                serde_json::json!({"cancelled": true})
            );
        }
        assert_eq!(
            approval_fields_input("input", "x".into()),
            serde_json::json!({"value": "x"})
        );
        assert_eq!(
            approval_fields_input("editor", "x".into()),
            serde_json::json!({"value": "x"})
        );
    }
    #[test]
    pub(crate) fn ask_parses_multiple_questions_labels_and_help() {
        let (questions, _) = parse_ask_questions(Some(&ask_input()));
        assert_eq!(questions.len(), 2);
        assert_eq!(questions[0].id, "one");
        assert_eq!(questions[0].label, "方向？");
        assert_eq!(questions[0].help, "选一个");
        assert_eq!(
            questions[1]
                .options
                .iter()
                .map(|option| option.label.as_str())
                .collect::<Vec<_>>(),
            ["A", "B"]
        );
        assert!(questions[1].multi);
    }
    #[test]
    pub(crate) fn ask_payload_uses_ids_labels_and_custom_input() {
        let (questions, _) = parse_ask_questions(Some(&ask_input()));
        let custom = Rc::new(std::cell::RefCell::new(String::new()));
        let selected = Rc::new(std::cell::RefCell::new(vec!["左".into()]));
        let answers = approval_ask_fields(
            &questions,
            &[
                (selected.clone(), custom.clone()),
                (
                    Rc::new(std::cell::RefCell::new(vec![])),
                    Rc::new(std::cell::RefCell::new(" 自由文本 ".into())),
                ),
            ],
        );
        assert_eq!(
            answers,
            serde_json::json!({"answers": [{"id": "one", "selectedOptions": ["左"]}, {"id": "two", "selectedOptions": [], "customInput": "自由文本"}]})
        );
    }
    pub(crate) fn ask_timeout_request() -> serde_json::Value {
        serde_json::json!({"questions": [
            {"id": "q1", "question": "方向", "options": ["左", "右"], "recommended": 1},
            {"id": "q2", "question": "功能", "multi": true, "options": ["A", "B"], "recommended": 0}
        ]})
    }

    #[test]
    pub(crate) fn ask_timeout_requires_every_question_to_have_a_valid_recommendation() {
        assert!(recommended_ask_fields(&ask_timeout_request()).is_some());
        for request in [
            serde_json::json!({"questions": []}),
            serde_json::json!({"questions": [{"id": "q", "options": ["A"]}]}),
            serde_json::json!({"questions": [{"id": "q", "options": ["A"], "recommended": 1}]}),
            serde_json::json!({"questions": [{"id": "q", "options": ["A"], "recommended": -1}]}),
        ] {
            assert!(recommended_ask_fields(&request).is_none());
        }
    }

    #[test]
    pub(crate) fn ask_timeout_payload_contains_only_recommended_options() {
        let fields = recommended_ask_fields(&ask_timeout_request()).unwrap();
        assert_eq!(
            fields,
            serde_json::json!({"answers": [
                {"id": "q1", "selectedOptions": ["右"]},
                {"id": "q2", "selectedOptions": ["A"]}
            ]})
        );
    }

    #[test]
    pub(crate) fn ask_timeout_stops_on_user_intent_and_submits_once() {
        let request = ask_timeout_request();
        let mut timer = AskTimeout::new(&request, 5, true);
        assert_eq!(timer.remaining(), Duration::from_secs(300));
        timer.tick();
        assert_eq!(timer.remaining(), Duration::from_secs(299));
        timer.stop_for_edit();
        assert!(timer.stopped());
        timer.tick();
        assert!(timer.take_submission().is_none());

        let mut timer = AskTimeout::new(&request, 5, true);
        timer.stop_by_user();
        assert!(timer.stopped());
        assert!(timer.take_submission().is_none());

        let mut timer = AskTimeout::new(&request, 5, true);
        for _ in 0..300 {
            timer.tick();
        }
        assert!(timer.take_submission().is_some());
        assert!(timer.take_submission().is_none());
        assert!(timer.auto_submitted());
    }

    #[test]
    pub(crate) fn ask_timeout_never_starts_for_disabled_non_ask_or_blocked_requests() {
        assert!(
            AskTimeout::new(&serde_json::json!({"method": "select"}), 5, true)
                .remaining()
                .is_zero()
        );
        assert_eq!(
            AskTimeout::new(&ask_timeout_request(), 0, true).remaining(),
            Duration::from_secs(60)
        );
        let blocked = serde_json::json!({"questions": [{"id": "q", "options": ["A"]}]});
        assert!(AskTimeout::new(&blocked, 5, true).remaining().is_zero());
        assert!(AskTimeout::new(&ask_timeout_request(), 5, false)
            .remaining()
            .is_zero());
    }

    #[test]
    pub(crate) fn automatic_ask_uses_recommendation_or_explicit_fallback() {
        let request = serde_json::json!({
            "questions": [
                {"id": "q1", "question": "选择", "options": ["A", "B"], "recommended": 1},
                {"id": "q2", "question": "继续", "options": ["是", "否"]}
            ]
        });
        let fields = automatic_ask_fields(&request).unwrap();
        assert_eq!(fields["answers"][0]["id"], "q1");
        assert_eq!(
            fields["answers"][0]["selectedOptions"],
            serde_json::json!(["B"])
        );
        assert!(fields["answers"][0].get("customInput").is_none());
        assert_eq!(fields["answers"][1]["id"], "q2");
        assert_eq!(
            fields["answers"][1]["selectedOptions"],
            serde_json::json!([])
        );
        assert!(fields["answers"][1]["customInput"]
            .as_str()
            .unwrap()
            .contains("最佳判断"));
        assert!(automatic_ask_fields(&serde_json::json!({"questions": []})).is_none());
    }

    #[test]
    pub(crate) fn legacy_ask_form_timeout_uses_only_preselected_choices() {
        let request = serde_json::json!({
            "method": "form",
            "html": "<form><fieldset><legend>方向？</legend><label><input type='radio' name='one' value='左'></label><label><input type='radio' name='one' value='右' checked> 右</label></fieldset><fieldset><legend>功能？</legend><label><input type='checkbox' name='two' value='A'></label><label><input type='checkbox' name='two' value='B' checked> B</label></fieldset></form>"
        });
        let fields = recommended_ask_fields(&request).unwrap();
        assert_eq!(
            fields,
            serde_json::json!({"data": {"one": "右", "two": ["B"]}})
        );
        let mut timer = AskTimeout::new(&request, 1, true);
        for _ in 0..60 {
            timer.tick();
        }
        assert_eq!(timer.take_submission(), Some(fields));

        for html in [
            "<form><input name='text' value='不能自动提交'></form>",
            "<form><input type='radio' name='choice' value='A'></form>",
            "<form><input type='radio' name='choice' value='A' checked><input type='file' name='upload'></form>",
            "<form><select name='choice'><option value='A' selected>A</option><option value='B'>B</option></select></form>",
        ] {
            assert!(recommended_ask_fields(&serde_json::json!({
                "method": "form",
                "html": html
            }))
            .is_none());
        }
    }

    #[test]
    pub(crate) fn automatic_form_uses_defaults_and_requires_mandatory_text() {
        let request = serde_json::json!({
            "html": "<form><input name='goal' value='ship'><input name='note'><select name='mode'><option value='safe' selected>安全</option><option value='fast'>快速</option></select></form>"
        });
        let fields = automatic_form_fields(&request).unwrap();
        assert_eq!(fields["data"]["goal"], "ship");
        assert_eq!(fields["data"]["note"], "");
        assert_eq!(fields["data"]["mode"], "safe");
        let required = serde_json::json!({
            "html": "<form><input name='goal' required></form>"
        });
        assert!(automatic_form_fields(&required).is_none());
        assert!(automatic_form_fields(&serde_json::json!({"html": "<form></form>"})).is_none());
    }

    #[test]
    pub(crate) fn ask_multi_and_other_sentinel() {
        let (questions, _) = parse_ask_questions(Some(
            &serde_json::json!({"questions": [{"id": "q", "question": "多选", "multi": true, "options": ["A", "Other (type your own)", "B"]}]}),
        ));
        assert_eq!(
            questions[0]
                .options
                .iter()
                .map(|option| option.label.as_str())
                .collect::<Vec<_>>(),
            ["A", "B"]
        );
        assert!(questions[0].multi);
    }
    #[test]
    pub(crate) fn select_object_options_keep_values_labels_and_descriptions() {
        let options = parse_select_options(
            &serde_json::json!({"options": ["plain", {"label": "显示名", "value": "wire-value", "description": "说明"}, {"label": "名称", "id": "id-value"}], "optionDetails": [{"description": "plain detail"}]}),
        );
        assert_eq!(options[0].label, "plain");
        assert_eq!(options[0].value, "plain");
        assert_eq!(options[0].description.as_deref(), Some("plain detail"));
        assert_eq!(options[1].label, "显示名");
        assert_eq!(options[1].value, "wire-value");
        assert_eq!(options[1].description.as_deref(), Some("说明"));
        assert_eq!(options[2].value, "id-value");
    }
    #[test]
    pub(crate) fn select_checked_indices_and_done_row_keep_raw_value() {
        let request = serde_json::json!({"selectionMarker": "checkbox", "checkedIndices": [1], "options": ["A", {"label": "B", "value": "b"}, "\u{1b}[32m✓ Done selecting\u{1b}[0m"]});
        let options = parse_select_options(&request);
        assert_eq!(options[1].value, "b");
        assert!(options[2].done);
        assert_eq!(select_checked_indices(&request, options.len()), [1]);
        assert_eq!(clean_select_label(&options[2].label), "✓ Done selecting");
        assert_eq!(options[2].value, "\u{1b}[32m✓ Done selecting\u{1b}[0m");
        assert!(is_select_done_label("Next →"));
    }
    #[test]
    pub(crate) fn secret_requests_are_masked_only_by_explicit_flag() {
        assert_eq!(
            approval_input_secret(&serde_json::json!({"secret": true})),
            true
        );
        assert_eq!(
            approval_input_secret(&serde_json::json!({"secret": false})),
            false
        );
        assert_eq!(approval_input_secret(&serde_json::json!({})), false);
    }
    #[test]
    pub(crate) fn ask_recommended_and_empty_answer_validation() {
        let (questions, _) = parse_ask_questions(Some(
            &serde_json::json!({"questions": [{"id": "one", "question": "方向？", "recommended": 1, "options": ["左", "右"]}, {"id": "two", "question": "功能？", "multi": true, "options": ["A", "B"]}]}),
        ));
        assert_eq!(questions[0].recommended, Some(1));
        assert_eq!(questions[1].recommended, None);
        let recommended = Rc::new(std::cell::RefCell::new(vec!["右".into()]));
        let empty = Rc::new(std::cell::RefCell::new(String::new()));
        let empty_multi = Rc::new(std::cell::RefCell::new(String::new()));
        let mut controls = vec![
            (recommended.clone(), empty.clone()),
            (
                Rc::new(std::cell::RefCell::new(vec!["A".into()])),
                empty_multi,
            ),
        ];
        assert!(validate_ask_answers(&questions, &controls).is_ok());
        let answers = approval_ask_fields(&questions, &controls);
        assert_eq!(
            answers["answers"][0]["selectedOptions"],
            serde_json::json!(["右"])
        );
        controls[0] = (
            Rc::new(std::cell::RefCell::new(vec![])),
            Rc::new(std::cell::RefCell::new(String::new())),
        );
        assert!(validate_ask_answers(&questions, &controls).is_err());
        let custom = Rc::new(std::cell::RefCell::new(" 自定义 ".into()));
        assert!(validate_ask_answers(
            &questions,
            &[
                (recommended, Rc::new(std::cell::RefCell::new(String::new()))),
                (Rc::new(std::cell::RefCell::new(vec![])), custom)
            ]
        )
        .is_ok());
    }

    pub(crate) fn plain_form_field(name: &str, multiline: bool) -> FormField {
        FormField {
            name: name.into(),
            label: name.into(),
            value: String::new(),
            kind: FormKind::Text,
            input_type: "text".into(),
            options: Vec::new(),
            multiple: false,
            multiline,
            numeric: false,
            hidden: false,
            disabled: false,
            required: false,
            other: false,
            placeholder: String::new(),
        }
    }

    pub(crate) fn choice_form_field(name: &str, option_count: usize, other: bool) -> FormField {
        FormField {
            name: name.into(),
            label: name.into(),
            value: String::new(),
            kind: FormKind::Choice,
            input_type: "radio".into(),
            options: (0..option_count)
                .map(|index| FormOption {
                    label: format!("选项{index}"),
                    value: format!("v{index}"),
                    checked: false,
                    disabled: false,
                })
                .collect(),
            multiple: false,
            multiline: false,
            numeric: false,
            hidden: false,
            disabled: false,
            required: false,
            other,
            placeholder: String::new(),
        }
    }

    pub(crate) fn page_names<'a>(pages: &[Vec<usize>], fields: &'a [FormField]) -> Vec<Vec<&'a str>> {
        pages
            .iter()
            .map(|page| page.iter().map(|index| fields[*index].name.as_str()).collect())
            .collect()
    }

    pub(crate) fn paginate(fields: &[FormField]) -> Vec<Vec<usize>> {
        let visible: Vec<usize> = (0..fields.len()).collect();
        paginate_form_fields(fields, &visible)
    }

    #[test]
    pub(crate) fn paginate_form_fields_follows_tauri_row_budget() {
        let light = vec![
            plain_form_field("a", false),
            plain_form_field("b", false),
            plain_form_field("c", false),
            plain_form_field("d", false),
        ];
        assert_eq!(
            page_names(&paginate(&light), &light),
            vec![vec!["a", "b"], vec!["c", "d"]]
        );

        let three = &light[..3];
        assert_eq!(page_names(&paginate(three), three), vec![vec!["a", "b", "c"]]);

        let mixed = vec![
            plain_form_field("a", false),
            plain_form_field("b", false),
            plain_form_field("note", true),
            plain_form_field("c", false),
            plain_form_field("d", false),
        ];
        assert_eq!(
            page_names(&paginate(&mixed), &mixed),
            vec![vec!["a", "b"], vec!["note"], vec!["c", "d"]]
        );

        let heavy = vec![
            plain_form_field("a", false),
            choice_form_field("many", 5, false),
            choice_form_field("four", 4, false),
            choice_form_field("other", 3, true),
            plain_form_field("b", false),
        ];
        assert_eq!(
            page_names(&paginate(&heavy), &heavy),
            vec![vec!["a"], vec!["many"], vec!["four"], vec!["other", "b"]]
        );
    }

    #[test]
    pub(crate) fn parse_form_media_keeps_img_and_sanitized_svg() {
        let media = parse_form_media(
            "<p>说明 &amp; 引用</p><img src=\"https://a/b.png?x=1&amp;y=2\" alt=\"图\">\
             <svg viewBox=\"0 0 10 10\" onload=\"alert(1)\"><script>bad()</script>\
             <foreignObject><div>x</div></foreignObject><circle r=\"1\"/></svg>",
        );
        assert_eq!(media.len(), 2);
        assert_eq!(media[0].kind, "img");
        assert_eq!(media[0].src, "https://a/b.png?x=1&y=2");
        assert_eq!(media[0].alt, "图");
        assert_eq!(media[1].kind, "svg");
        let svg = sanitize_svg(&media[1].src);
        assert!(svg.contains("<svg") && svg.contains("<circle"));
        assert!(!svg.contains("script") && !svg.contains("onload") && !svg.contains("foreignObject"));
        assert_eq!(parse_form_media("<p>纯文本</p>").len(), 0);
    }

    #[test]
    pub(crate) fn select_cursor_uses_initial_index_and_keeps_continuation_frame() {
        let request = serde_json::json!({"initialIndex": 2, "options": ["a", "b", "c"]});
        assert_eq!(select_initial_cursor(&request, 3), 2);
        assert_eq!(select_initial_cursor(&serde_json::json!({"initialIndex": 9}), 3), 0);
        assert_eq!(select_initial_cursor(&serde_json::json!({}), 3), 0);
        assert_eq!(select_cursor(Some(1), 2, 3), 1);
        assert_eq!(select_cursor(Some(5), 2, 3), 2);
        assert_eq!(select_cursor(None, 2, 3), 2);

        let first = serde_json::json!({"selectionMarker": "checkbox", "message": "选哪些？", "options": ["A", "B"], "checkedIndices": [0]});
        let next_frame = serde_json::json!({"selectionMarker": "checkbox", "message": "选哪些？", "options": ["A", "B"], "checkedIndices": [0, 1], "id": "new-id"});
        let different_question = serde_json::json!({"selectionMarker": "checkbox", "message": "另一题", "options": ["A", "B"], "checkedIndices": [0]});
        let different_options = serde_json::json!({"selectionMarker": "checkbox", "message": "选哪些？", "options": ["A", "C"], "checkedIndices": [0]});
        let key = |value: &serde_json::Value| {
            select_question_key(value, &parse_select_options(value))
        };
        assert_eq!(key(&first), key(&next_frame));
        assert_ne!(key(&first), key(&different_question));
        assert_ne!(key(&first), key(&different_options));
    }

    #[test]
    pub(crate) fn required_choice_field_rejects_empty_and_accepts_choice_or_other() {
        let mut field = choice_form_field("pick", 2, true);
        field.required = true;
        let state = Rc::new(FormChoiceState::new(&field));
        assert!(form_choice_missing_required(&field, &state));
        state.single.set(1);
        assert!(!form_choice_missing_required(&field, &state));
        state.single.set(3);
        assert!(!form_choice_missing_required(&field, &state), "选中 Other 即算已答（同 Tauri draft.choice）");
        state.single.set(0);
        assert!(form_choice_missing_required(&field, &state));
        *state.custom.borrow_mut() = "自填".into();
        assert!(!form_choice_missing_required(&field, &state));
    }
}

pub(crate) fn welcome_quick_action(
    id: &'static str,
    icon: &'static str,
    label: &'static str,
    event: UiEvent,
    weak: &Rc<my_gpui_kit::WeakEntity<Workbench>>,
    cx: &my_gpui_kit::App,
) -> impl IntoElement {
    let weak = weak.clone();
    let p = my_gpui_kit::palette(cx);
    div().id(id).test_support().h(px(36.0)).child(
        my_gpui_kit::component::button::Button::new(format!("{id}-action"))
            .size_full()
            .px_3()
            .flex()
            .items_center()
            .gap_1()
            .rounded(px(8.0))
            .border_1()
            .border_color(p.glass_border)
            .bg(p.glass_bg)
            .text_xs()
            .text_color(p.text_secondary)
            .accessibility_label(label)
            .on_click(move |_, _, cx| emit_to(weak.clone(), event.clone(), cx))
            .child(MyIcon::new(icon).size(px(crate::ui_metrics::icon::INLINE)))
            .child(label),
    )
}

pub(crate) fn migrate_project_session_id(dirs: &omp_core::host::AppDirs, temporary: &str, real: &str) {
    let path = match omp_core::sidebar_state::ProjectsState::projects_path(dirs) {
        Ok(path) => path,
        Err(error) => {
            log::warn!("迁移会话项目状态失败：{error}");
            return;
        }
    };
    if let Err(error) = omp_core::app_state::update_direct_json(dirs, &path, |data| {
        for field in [
            "sessionNames",
            "sessionPersonas",
            "pinnedSessions",
            "sessionLabels",
        ] {
            if let Some(map) = data
                .get_mut(field)
                .and_then(serde_json::Value::as_object_mut)
            {
                if let Some(value) = map.remove(temporary) {
                    map.insert(real.into(), value);
                }
            }
        }
        Ok(())
    }) {
        log::warn!("迁移会话项目状态失败：{error}");
    }
}

pub(crate) fn project_display_name(
    state: Option<&omp_core::sidebar_state::ProjectsState>,
    path: &str,
) -> String {
    state
        .and_then(|state| {
            let normalized = omp_core::desktop_sessions::normalize_path(path);
            state
                .projects
                .iter()
                .find(|(key, _)| omp_core::desktop_sessions::normalize_path(key) == normalized)
                .and_then(|(_, meta)| meta.name.clone())
        })
        .filter(|name| !name.trim().is_empty())
        .unwrap_or_else(|| path_label(path).to_string())
}

pub(crate) fn emit_to(
    weak: Rc<my_gpui_kit::WeakEntity<Workbench>>,
    event: UiEvent,
    cx: &mut my_gpui_kit::App,
) {
    if let Some(entity) = weak.upgrade() {
        entity.update(cx, |_, cx| cx.emit(event));
    }
}

/// 右侧面板标题条最多直接展示的标签数，其余收进溢出菜单。
pub const SIDE_PANEL_VISIBLE_TABS: usize = 3;

/// 把已打开标签切成「直接可见」与「溢出菜单」两份：当前标签始终可见。
pub fn split_side_panel_tabs(
    tabs: &[SidePanel],
    active: SidePanel,
    max_visible: usize,
) -> (Vec<SidePanel>, Vec<SidePanel>) {
    let limit = max_visible.max(1);
    if tabs.len() <= limit || !tabs.contains(&active) {
        return (tabs.to_vec(), Vec::new());
    }
    let mut visible: Vec<SidePanel> = tabs
        .iter()
        .copied()
        .filter(|panel| *panel != active)
        .take(limit - 1)
        .collect();
    visible.push(active);
    let overflow = tabs
        .iter()
        .copied()
        .filter(|panel| !visible.contains(panel))
        .collect();
    (visible, overflow)
}
