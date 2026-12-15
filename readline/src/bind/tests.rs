use super::*;
use crate::keymap::KeyMap;

#[test]
fn bind_api_gates_vi_register_command_and_tables_on_inputrc_variable() {
    let mut keymap = KeyMap::emacs_default();
    let config = Config::default();
    let mut vars = Variables::default_for_config(&config);
    assert!(!vars.is_on("sushline-vi-registers"));
    let mut api = BindApi::with_config(&mut keymap, &mut vars, &config);

    assert!(
        !api.print(BindQuery::ListFunctionNames)
            .lines()
            .any(|name| name == "vi-set-register")
    );
    assert_eq!(
        api.print(BindQuery::QueryFunction("vi-set-register".to_string())),
        "vi-set-register is not a function\n"
    );
    // GNU unbinds unknown functions instead of failing the line.
    assert!(api.apply_line("\"Q\": vi-set-register").is_ok());
    assert!(api.unbind_command("vi-set-register").is_err());

    api.apply_line("set sushline-vi-registers on").unwrap();
    assert!(
        api.print(BindQuery::PrintVariablesReusable)
            .lines()
            .any(|line| line == "set sushline-vi-registers on")
    );
    api.apply_line("set keymap vi-command").unwrap();
    api.apply_line("\"Q\": vi-set-register").unwrap();
    assert!(
        api.print(BindQuery::ListFunctionNames)
            .lines()
            .any(|name| name == "vi-set-register")
    );
    assert!(
        api.print(BindQuery::PrintFunctions)
            .contains("vi-set-register can be found on \"Q\".")
    );
    assert_eq!(
        api.print(BindQuery::QueryFunction("vi-set-register".to_string())),
        "vi-set-register can be invoked via \"Q\".\n"
    );
    assert!(
        api.print(BindQuery::PrintReusable)
            .contains("\"Q\": vi-set-register")
    );

    api.apply_line("set sushline-vi-registers off").unwrap();
    assert!(
        !api.print(BindQuery::ListFunctionNames)
            .lines()
            .any(|name| name == "vi-set-register")
    );
    assert!(
        !api.print(BindQuery::PrintReusable)
            .contains("vi-set-register")
    );
}

#[test]
fn bind_api_prints_stable_reusable_bindings() {
    let mut keymap = KeyMap::emacs_default();
    let mut vars = Variables::new();
    let mut api = BindApi::with_config(&mut keymap, &mut vars, &Config::default());
    api.apply_line("\"\\C-o\": \"echo hi\"").unwrap();
    let printed = api.print(BindQuery::PrintMacrosReusable);
    assert_eq!(printed, "\"\\C-o\": \"echo hi\"\n");
    // GNU's full `bind -p` lists function bindings only; macros never
    // appear there (they are listed by `bind -s` above).
    assert!(
        !api.print(BindQuery::PrintReusable).contains("echo hi"),
        "full reusable listing must exclude macro bindings"
    );
}

#[test]
fn bind_x_builtin_args_query_and_remove_application_commands() {
    let mut keymap = KeyMap::emacs_default();
    let mut vars = Variables::new();
    let mut api = BindApi::with_config(&mut keymap, &mut vars, &Config::default());

    let output = api
        .apply_builtin_args(&["-x", "\"\\C-o\": \"echo $READLINE_LINE\"", "-X"])
        .output;
    assert_eq!(output, "\"\\C-o\" \"echo $READLINE_LINE\"\n");
    assert_eq!(
        api.print(BindQuery::PrintApplicationCommands),
        "\"\\C-o\" executes `echo $READLINE_LINE`\n"
    );
    assert!(api.unbind_application_command("\"\\C-o\"").unwrap());
    assert_eq!(api.print(BindQuery::PrintApplicationCommandsReusable), "");
}

#[test]
fn bind_x_reusable_output_can_be_read_back() {
    let mut keymap = KeyMap::emacs_default();
    let mut vars = Variables::new();
    let mut api = BindApi::with_config(&mut keymap, &mut vars, &Config::default());
    let output = api
        .apply_builtin_args(&["-x", "\"\\C-x\\C-a\": echo hi", "-X"])
        .output;

    let mut keymap = KeyMap::emacs_default();
    let mut vars = Variables::new();
    let mut api = BindApi::with_config(&mut keymap, &mut vars, &Config::default());
    {
        let outcome = api.apply_builtin_args(&["-x", output.trim()]);
        assert!(outcome.success);
        assert!(outcome.diagnostics.is_empty());
    }

    assert_eq!(
        api.print(BindQuery::PrintApplicationCommandsReusable),
        output
    );
}

#[test]
fn bind_builtin_args_cover_common_query_options() {
    let mut keymap = KeyMap::emacs_default();
    let mut vars = Variables::new();
    let mut api = BindApi::with_config(&mut keymap, &mut vars, &Config::default());

    let output = api.apply_builtin_args(&["-q", "yank"]).output;
    assert_eq!(output, "yank can be invoked via \"\\C-y\".\n");
    {
        let outcome = api.apply_builtin_args(&["-r", "\"\\C-y\""]);
        assert!(outcome.success);
        assert!(outcome.diagnostics.is_empty());
    }
    assert_eq!(
        api.apply_builtin_args(&["-q", "yank"]).output,
        "yank is not bound to any keys.\n"
    );
    {
        let outcome = api.apply_builtin_args(&["-m", "vi-insert", "-r", "\"\\C-y\""]);
        assert!(outcome.success);
        assert!(outcome.diagnostics.is_empty());
    }
    assert_eq!(
        api.apply_builtin_args(&["-q", "yank"]).output,
        "yank is not bound to any keys.\n"
    );
    {
        let outcome = api.apply_builtin_args(&["-m", "vi-command", "-r", "\"\\C-y\""]);
        assert!(outcome.success);
        assert!(outcome.diagnostics.is_empty());
    }
    assert_eq!(
        api.apply_builtin_args(&["-q", "yank"]).output,
        "yank is not bound to any keys.\n"
    );
}

#[test]
fn bind_f_builtin_arg_reads_inputrc_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("inputrc");
    std::fs::write(
        &path,
        "\"\\C-o\": beginning-of-line\nset completion-ignore-case on\n",
    )
    .unwrap();

    let mut keymap = KeyMap::emacs_default();
    let mut vars = Variables::new();
    let mut api = BindApi::with_config(&mut keymap, &mut vars, &Config::default());
    {
        let outcome = api.apply_builtin_args(&["-f", path.to_str().unwrap()]);
        assert!(outcome.success);
        assert!(outcome.diagnostics.is_empty());
    }

    let query = api.print(BindQuery::QueryFunction("beginning-of-line".to_string()));
    assert!(query.contains("\"\\C-a\""));
    assert!(query.contains("\"\\C-o\""));
    assert_eq!(vars["completion-ignore-case"], "on");
}

#[test]
fn bind_f_uses_runtime_config_for_conditionals() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("inputrc");
    std::fs::write(&file, "$if custom-app\n\"\\C-a\": end-of-line\n$endif\n").unwrap();

    let mut keymap = KeyMap::emacs_default();
    let mut vars = Variables::new();
    let config = Config {
        application_name: "custom-app".to_string(),
        ..Default::default()
    };
    let mut api = BindApi::with_config(&mut keymap, &mut vars, &config);
    {
        let outcome = api.apply_builtin_args(&["-f", file.to_str().unwrap()]);
        assert!(outcome.success);
        assert!(outcome.diagnostics.is_empty());
    }

    assert!(
        api.print(BindQuery::QueryFunction("end-of-line".to_string()))
            .contains("\"\\C-a\"")
    );
}

#[test]
fn bind_f_resolves_absolute_includes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("inputrc");
    let included = dir.path().join("included");
    std::fs::write(&included, "\"\\C-p\": end-of-line\n").unwrap();
    std::fs::write(&path, format!("$include {}\n", included.display())).unwrap();

    let mut keymap = KeyMap::emacs_default();
    let mut vars = Variables::new();
    let mut api = BindApi::with_config(&mut keymap, &mut vars, &Config::default());
    {
        let outcome = api.apply_builtin_args(&["-f", path.to_str().unwrap()]);
        assert!(outcome.success);
        assert!(outcome.diagnostics.is_empty());
    }

    let query = api.print(BindQuery::QueryFunction("end-of-line".to_string()));
    assert!(query.contains("\"\\C-p\""));
}

#[test]
fn bind_x_accepts_named_key_specs() {
    let mut keymap = KeyMap::emacs_default();
    let mut vars = Variables::new();
    let mut api = BindApi::with_config(&mut keymap, &mut vars, &Config::default());
    {
        let outcome = api.apply_builtin_args(&["-x", "Control-x: echo bound"]);
        assert!(outcome.success);
        assert!(outcome.diagnostics.is_empty());
    }
    assert!(
        api.print(BindQuery::PrintApplicationCommands)
            .contains("echo bound")
    );
}

#[test]
fn bind_builtin_args_support_compound_print_options() {
    let mut keymap = KeyMap::emacs_default();
    let mut vars = Variables::new();
    let mut api = BindApi::with_config(&mut keymap, &mut vars, &Config::default());

    let output = api.apply_builtin_args(&["-lp"]).output;
    assert!(output.starts_with("abort\naccept-line\n"));
    assert!(output.contains("\"\\C-a\": beginning-of-line"));
}

#[test]
fn bind_builtin_args_reject_compound_options_that_need_arguments() {
    let mut keymap = KeyMap::emacs_default();
    let mut vars = Variables::new();
    let mut api = BindApi::with_config(&mut keymap, &mut vars, &Config::default());

    let outcome = api.apply_builtin_args(&["-lq"]);
    assert!(!outcome.success);
    assert!(outcome.output.is_empty());
    assert_eq!(outcome.diagnostics.len(), 1);
    assert_eq!(
        outcome.diagnostics[0].message,
        "-q: option requires an argument"
    );
}

#[test]
fn bind_api_emacs_submap_queries_and_mutations_use_relative_sequences() {
    use crate::keymap::KeyMapName;
    let mut keymap = KeyMap::emacs_default();
    let mut vars = Variables::new();
    let mut api = BindApi::with_config(&mut keymap, &mut vars, &Config::default())
        .with_target(KeyMapName::EmacsMeta);
    {
        let outcome = api.apply_builtin_args(&["-m", "emacs-meta", r#""a": "META""#]);
        assert!(outcome.success);
        assert!(outcome.diagnostics.is_empty());
    }
    assert_eq!(
        api.print(BindQuery::PrintMacrosReusable),
        "\"a\": \"META\"\n"
    );
    api = api.with_target(KeyMapName::Emacs);
    {
        let outcome = api.apply_builtin_args(&["-m", "emacs", r#""\ea": "ROOT""#]);
        assert!(outcome.success);
        assert!(outcome.diagnostics.is_empty());
    }
    assert_eq!(
        api.print(BindQuery::PrintMacrosReusable),
        "\"\\ea\": \"ROOT\"\n"
    );
    api = api.with_target(KeyMapName::EmacsMeta);
    assert_eq!(
        api.print(BindQuery::PrintMacrosReusable),
        "\"a\": \"ROOT\"\n"
    );
    assert!(api.unbind_key("a").unwrap());
    assert_eq!(api.print(BindQuery::PrintMacrosReusable), "");
    api.apply_line(r#""\C-xa": beginning-of-line"#).unwrap();
    assert!(
        api.print(BindQuery::QueryFunction("beginning-of-line".into()))
            .contains(r#""\C-xa""#)
    );
    assert!(
        api.print(BindQuery::PrintReusable)
            .contains(r#""\C-xa": beginning-of-line"#)
    );
    api.unbind_command("beginning-of-line").unwrap();
    assert_eq!(
        api.print(BindQuery::QueryFunction("beginning-of-line".into())),
        "beginning-of-line is not bound to any keys.\n"
    );
    // Application-command print/remove paths use the same view as macros/functions.
    api.bind_application_command("z", "app").unwrap();
    assert_eq!(
        api.print(BindQuery::PrintApplicationCommandsReusable),
        "\"z\" \"app\"\n"
    );
    api = api.with_target(KeyMapName::Emacs);
    assert!(api.unbind_application_command(r#""\ez""#).unwrap());
    api = api.with_target(KeyMapName::EmacsCtlx);
    {
        let outcome = api.apply_builtin_args(&["-m", "emacs-ctlx", r#""a": "CTLX""#]);
        assert!(outcome.success);
        assert!(outcome.diagnostics.is_empty());
    }
    assert_eq!(
        api.print(BindQuery::PrintMacrosReusable),
        "\"a\": \"CTLX\"\n"
    );
    {
        let outcome = api.apply_builtin_args(&["-m", "emacs", "-r", r#""\C-xa""#]);
        assert!(outcome.success);
        assert!(outcome.diagnostics.is_empty());
    }
    api = api.with_target(KeyMapName::Emacs);
    assert_eq!(api.print(BindQuery::PrintMacrosReusable), "");
}

#[test]
fn bind_unbound_query_period_does_not_change_function_listing() {
    for map in [
        "emacs-standard",
        "emacs-meta",
        "emacs-ctlx",
        "vi-insert",
        "vi-command",
    ] {
        let mut keymap = KeyMap::emacs_default();
        let mut vars = Variables::new();
        let mut api = BindApi::with_config(&mut keymap, &mut vars, &Config::default());
        {
            let outcome = api.apply_builtin_args(&["-m", map, "-u", "abort"]);
            assert!(outcome.success);
            assert!(outcome.diagnostics.is_empty());
        }
        assert_eq!(
            api.apply_builtin_args(&["-m", map, "-q", "abort"]).output,
            "abort is not bound to any keys.\n",
            "{map}"
        );
        assert_eq!(
            api.apply_builtin_args(&["-m", map, "-P"])
                .output
                .lines()
                .find(|line| line.starts_with("abort ")),
            Some("abort is not bound to any keys"),
            "{map}"
        );
    }
}

#[test]
fn bind_submap_macro_formats_keep_ordinary_order_and_put_fallback_last() {
    for (map, prefix) in [("emacs-meta", r"\e"), ("emacs-ctlx", r"\C-x")] {
        let mut keymap = KeyMap::emacs_default();
        let mut vars = Variables::new();
        let mut api = BindApi::with_config(&mut keymap, &mut vars, &Config::default());
        let root = format!(r#""{prefix}": "ROOT""#);
        {
            let outcome = api.apply_builtin_args(&["-m", "emacs-standard", &root]);
            assert!(outcome.success);
            assert!(outcome.diagnostics.is_empty());
        }
        {
            let outcome = api.apply_builtin_args(&[
                "-m",
                map,
                r#""z": "LAST""#,
                r#""\C-xa": "CHILD""#,
                r#""a": "FIRST""#,
            ]);
            assert!(outcome.success);
            assert!(outcome.diagnostics.is_empty());
        }
        assert_eq!(
            api.apply_builtin_args(&["-m", map, "-s"]).output,
            "\"\\C-xa\": \"CHILD\"\n\"a\": \"FIRST\"\n\"z\": \"LAST\"\n\"\": \"ROOT\"\n",
            "{map}"
        );
        assert_eq!(
            api.apply_builtin_args(&["-m", map, "-S"]).output,
            "\\C-xa outputs CHILD\na outputs FIRST\nz outputs LAST\n outputs ROOT\n",
            "{map}"
        );
    }
}

#[test]
fn bind_function_lines_list_keys_in_byte_order_and_truncate_after_five() {
    let mut keymap = KeyMap::emacs_default();
    let mut vars = Variables::new();
    let mut api = BindApi::with_config(&mut keymap, &mut vars, &Config::default());

    // Raw-byte order puts \C-h (0x08) before \C-? (0x7f), unlike the
    // formatted spellings' textual order.
    assert_eq!(
        api.print(BindQuery::QueryFunction("backward-delete-char".to_string())),
        "backward-delete-char can be invoked via \"\\C-h\", \"\\C-?\".\n"
    );

    // More than five keys: GNU shows the first five by bytes, then ", ...".
    api.apply_line("\"\\C-a\": abort").unwrap();
    api.apply_line("\"\\C-z\": abort").unwrap();
    api.apply_line("\"z\": abort").unwrap();
    assert_eq!(
        api.print(BindQuery::QueryFunction("abort".to_string())),
        "abort can be invoked via \"\\C-a\", \"\\C-g\", \"\\C-x\\C-g\", \"\\C-z\", \"\\e\\C-g\", ...\n"
    );
    assert!(api.print(BindQuery::PrintFunctions).contains(
        "abort can be found on \"\\C-a\", \"\\C-g\", \"\\C-x\\C-g\", \"\\C-z\", \"\\e\\C-g\", ..."
    ));
}

#[test]
fn bind_print_modes_list_keys_in_raw_byte_order() {
    let mut keymap = KeyMap::emacs_default();
    let mut vars = Variables::new();
    let mut api = BindApi::with_config(&mut keymap, &mut vars, &Config::default());

    // Full `bind -p` begins with a blank line and orders each function's
    // keys by raw bytes: \C-h (0x08) before \C-? (0x7f).
    let printed = api.print(BindQuery::PrintReusable);
    assert!(printed.starts_with("\n\"\\C-g\": abort\n"), "{printed:.40}");
    let h = printed.find("\"\\C-h\": backward-delete-char").unwrap();
    let q = printed.find("\"\\C-?\": backward-delete-char").unwrap();
    assert!(h < q, "raw-byte order expected:\n{printed}");

    // Macros: both forms order by underlying bytes (\C-h, \ea, \C-?).
    api.apply_line("\"\\C-h\": \"AB\"").unwrap();
    api.apply_line("\"\\C-?\": \"CD\"").unwrap();
    api.apply_line("\"\\ea\": \"EF\"").unwrap();
    assert_eq!(
        api.print(BindQuery::PrintMacrosReusable),
        "\"\\C-h\": \"AB\"\n\"\\ea\": \"EF\"\n\"\\C-?\": \"CD\"\n"
    );
    assert_eq!(
        api.print(BindQuery::PrintMacros),
        "\\C-h outputs AB\n\\ea outputs EF\n\\C-? outputs CD\n"
    );

    // Application commands: both forms order by underlying bytes.
    let mut keymap = KeyMap::emacs_default();
    let mut vars = Variables::new();
    let mut api = BindApi::with_config(&mut keymap, &mut vars, &Config::default());
    {
        let outcome = api.apply_builtin_args(&[
            "-x",
            "\"\\C-h\": echo a",
            "-x",
            "\"\\C-?\": echo b",
            "-x",
            "\"\\ea\": echo c",
        ]);
        assert!(outcome.success);
        assert!(outcome.diagnostics.is_empty());
    }
    assert_eq!(
        api.print(BindQuery::PrintApplicationCommandsReusable),
        "\"\\C-h\" \"echo a\"\n\"\\ea\" \"echo c\"\n\"\\C-?\" \"echo b\"\n"
    );
    assert_eq!(
        api.print(BindQuery::PrintApplicationCommands),
        "\"\\C-h\" executes `echo a`\n\"\\ea\" executes `echo c`\n\"\\C-?\" executes `echo b`\n"
    );
}

#[test]
fn bind_p_filtered_prints_only_named_function_in_byte_order() {
    let mut keymap = KeyMap::emacs_default();
    let mut vars = Variables::new();
    let mut api = BindApi::with_config(&mut keymap, &mut vars, &Config::default());
    assert_eq!(
        api.apply_builtin_args(&["-p", "abort"]).output,
        "\"\\C-g\": abort\n\"\\C-x\\C-g\": abort\n\"\\e\\C-g\": abort\n"
    );
}

#[test]
fn bind_p_filtered_preserves_arg_order_and_duplicates() {
    let mut keymap = KeyMap::emacs_default();
    let mut vars = Variables::new();
    let mut api = BindApi::with_config(&mut keymap, &mut vars, &Config::default());
    let output = api
        .apply_builtin_args(&["-p", "self-insert", "abort"])
        .output;
    assert!(output.starts_with("\" \": self-insert\n"), "{output:?}");
    assert!(output.contains("\"\\C-g\": abort\n"));
    let abort_block = "\"\\C-g\": abort\n\"\\C-x\\C-g\": abort\n\"\\e\\C-g\": abort\n";
    let duplicated = api.apply_builtin_args(&["-p", "abort", "abort"]).output;
    assert_eq!(duplicated, format!("{abort_block}{abort_block}"));
}

#[test]
fn bind_p_and_cap_p_filtered_unknown_reports_not_bound() {
    let mut keymap = KeyMap::emacs_default();
    let mut vars = Variables::new();
    let mut api = BindApi::with_config(&mut keymap, &mut vars, &Config::default());
    assert_eq!(
        api.apply_builtin_args(&["-p", "nosuchfunc"]).output,
        "# nosuchfunc (not bound)\n"
    );
    assert_eq!(
        api.apply_builtin_args(&["-P", "nosuchfunc"]).output,
        "nosuchfunc is not bound to any keys\n"
    );
}

#[test]
fn bind_cap_p_filtered_prints_descriptive_line() {
    let mut keymap = KeyMap::emacs_default();
    let mut vars = Variables::new();
    let mut api = BindApi::with_config(&mut keymap, &mut vars, &Config::default());
    assert_eq!(
        api.apply_builtin_args(&["-P", "abort"]).output,
        "abort can be found on \"\\C-g\", \"\\C-x\\C-g\", \"\\e\\C-g\".\n"
    );
}

#[test]
fn bind_p_filtered_in_vi_insert_reports_not_bound() {
    let mut keymap = KeyMap::emacs_default();
    let mut vars = Variables::new();
    let mut api = BindApi::with_config(&mut keymap, &mut vars, &Config::default());
    assert_eq!(
        api.apply_builtin_args(&["-m", "vi-insert", "-p", "abort"])
            .output,
        "# abort (not bound)\n"
    );
}

#[test]
fn bind_attached_and_clustered_options_match_separate_args() {
    let mut keymap = KeyMap::emacs_default();
    let mut vars = Variables::new();
    let mut api = BindApi::with_config(&mut keymap, &mut vars, &Config::default());
    assert_eq!(
        api.apply_builtin_args(&["-mvi-insert", "-p", "abort"])
            .output,
        "# abort (not bound)\n"
    );
    let mut keymap = KeyMap::emacs_default();
    let mut vars = Variables::new();
    let mut api = BindApi::with_config(&mut keymap, &mut vars, &Config::default());
    let separate = api.apply_builtin_args(&["-q", "abort"]).output;
    let mut keymap = KeyMap::emacs_default();
    let mut vars = Variables::new();
    let mut api = BindApi::with_config(&mut keymap, &mut vars, &Config::default());
    assert_eq!(api.apply_builtin_args(&["-qabort"]).output, separate);
}

#[test]
fn bind_combined_print_order_follows_fixed_sequence() {
    let mut keymap = KeyMap::emacs_default();
    let config = Config::default();
    let mut vars = Variables::default_for_config(&config);
    let mut api = BindApi::with_config(&mut keymap, &mut vars, &config);
    api.apply_line(r#""\C-a": "AB""#).unwrap();
    {
        let outcome = api.apply_builtin_args(&["-x", r#""\C-o": echo hi"#]);
        assert!(outcome.success);
        assert!(outcome.diagnostics.is_empty());
    }
    let output = api
        .apply_builtin_args(&["-s", "-S", "-v", "-V", "-q", "abort", "-X"])
        .output;
    let reusable_macro = output.find("\"\\C-a\": \"AB\"").expect("reusable macro");
    let descriptive_macro = output.find("\\C-a outputs AB").expect("descriptive macro");
    let reusable_var = output.find("set bell-style").expect("reusable var");
    let descriptive_var = output
        .find("bell-style is set to")
        .expect("descriptive var");
    let query = output.find("abort can be invoked via").expect("query");
    let app = output.find("\"\\C-o\" \"echo hi\"").expect("app command");
    assert!(reusable_macro < descriptive_macro, "{output:?}");
    assert!(descriptive_macro < reusable_var, "{output:?}");
    assert!(reusable_var < descriptive_var, "{output:?}");
    assert!(descriptive_var < query, "{output:?}");
    assert!(query < app, "{output:?}");
}

#[test]
fn bind_prints_run_before_deferred_and_specs() {
    let mut keymap = KeyMap::emacs_default();
    let mut vars = Variables::new();
    let mut api = BindApi::with_config(&mut keymap, &mut vars, &Config::default());
    let output = api
        .apply_builtin_args(&["-u", "abort", "-q", "abort"])
        .output;
    assert_eq!(
        output,
        "abort can be invoked via \"\\C-g\", \"\\C-x\\C-g\", \"\\e\\C-g\".\n"
    );
    assert_eq!(
        api.apply_builtin_args(&["-q", "abort"]).output,
        "abort is not bound to any keys.\n"
    );
    let mut keymap = KeyMap::emacs_default();
    let mut vars = Variables::new();
    let mut api = BindApi::with_config(&mut keymap, &mut vars, &Config::default());
    assert_eq!(
        api.apply_builtin_args(&["-s", r#""\C-a": "AB""#]).output,
        ""
    );
    assert_eq!(
        api.apply_builtin_args(&["-s"]).output,
        "\"\\C-a\": \"AB\"\n"
    );
}

#[test]
fn bind_spec_errors_are_tolerated_but_recorded() {
    let mut keymap = KeyMap::emacs_default();
    let mut vars = Variables::new();
    let mut api = BindApi::with_config(&mut keymap, &mut vars, &Config::default());
    let outcome = api.apply_builtin_args(&["zz", r#""\C-a": "AB""#]);
    assert!(outcome.success);
    assert!(outcome.output.is_empty());
    assert_eq!(outcome.diagnostics.len(), 1);
    assert_eq!(
        outcome.diagnostics[0].message,
        "zz: no key sequence terminator"
    );
    assert_eq!(
        api.apply_builtin_args(&["-s"]).output,
        "\"\\C-a\": \"AB\"\n"
    );
}

#[test]
fn bind_double_dash_treats_dash_p_as_spec() {
    let mut keymap = KeyMap::emacs_default();
    let mut vars = Variables::new();
    let mut api = BindApi::with_config(&mut keymap, &mut vars, &Config::default());
    let outcome = api.apply_builtin_args(&["--", "-p"]);
    assert!(outcome.success);
    assert!(outcome.output.is_empty());
    assert_eq!(outcome.diagnostics.len(), 1);
    assert_eq!(outcome.diagnostics[0].message, "-p: unknown key modifier");
}

#[test]
fn bind_filtered_print_matches_function_names_case_insensitively() {
    let mut keymap = KeyMap::emacs_default();
    let mut vars = Variables::new();
    let mut api = BindApi::with_config(&mut keymap, &mut vars, &Config::default());
    assert_eq!(
        api.apply_builtin_args(&["-p", "ABORT"]).output,
        "\"\\C-g\": ABORT\n\"\\C-x\\C-g\": ABORT\n\"\\e\\C-g\": ABORT\n"
    );
    assert_eq!(
        api.apply_builtin_args(&["-P", "ABORT"]).output,
        "ABORT can be found on \"\\C-g\", \"\\C-x\\C-g\", \"\\e\\C-g\".\n"
    );

    assert_eq!(
        api.apply_builtin_args(&["-q", "ABORT"]).output,
        "ABORT can be invoked via \"\\C-g\", \"\\C-x\\C-g\", \"\\e\\C-g\".\n"
    );

    // GNU alias groups share one identity in any case: binding vi-bword
    // makes vi-bWord, VI-BWORD, and vi-backward-bigword report the key,
    // while the singleton vi-backward-word stays unbound.
    api.apply_line("\"\\C-o\": vi-bword").unwrap();
    for name in ["vi-bword", "vi-bWord", "VI-BWORD", "vi-backward-bigword"] {
        assert_eq!(
            api.print(BindQuery::QueryFunction(name.to_string())),
            format!("{name} can be invoked via \"\\C-o\".\n")
        );
    }
    assert_eq!(
        api.print(BindQuery::QueryFunction("vi-backward-word".to_string())),
        "vi-backward-word is not bound to any keys.\n"
    );

    // Binding specs resolve names through the same lookup: uppercase and
    // alias spellings bind the canonical function.
    let mut spec_keymap = KeyMap::emacs_default();
    let mut spec_vars = Variables::new();
    let spec_config = Config::default();
    let mut specs = BindApi::with_config(&mut spec_keymap, &mut spec_vars, &spec_config);
    specs.apply_line("\"\\C-o\": VI-BWORD").unwrap();
    assert_eq!(
        specs.print(BindQuery::QueryFunction("vi-bword".to_string())),
        "vi-bword can be invoked via \"\\C-o\".\n"
    );
    specs.apply_line("\"\\C-p\": ABORT").unwrap();
    assert!(
        specs
            .print(BindQuery::QueryFunction("abort".to_string()))
            .contains("\"\\C-p\"")
    );
}

#[test]
fn bind_set_keymap_aliases_store_gnu_canonical_names() {
    for (spec, expected) in [
        ("set keymap vi-move", "set keymap vi"),
        ("set keymap vi-command", "set keymap vi"),
        ("set keymap emacs-standard", "set keymap emacs"),
        ("set keymap Vi-Insert", "set keymap vi-insert"),
    ] {
        let mut keymap = KeyMap::emacs_default();
        let config = Config::default();
        let mut vars = Variables::default_for_config(&config);
        let mut api = BindApi::with_config(&mut keymap, &mut vars, &config);
        api.apply_line(spec).unwrap();
        assert!(
            api.print(BindQuery::PrintVariablesReusable)
                .lines()
                .any(|line| line == expected),
            "{spec}"
        );
    }
}

#[test]
fn bind_explicit_keymap_reports_target_map_canonical_name() {
    let mut keymap = KeyMap::emacs_default();
    let config = Config::default();
    let mut vars = Variables::default_for_config(&config);
    let mut api = BindApi::with_config(&mut keymap, &mut vars, &config);
    let output = api.apply_builtin_args(&["-m", "vi-insert", "-v"]).output;
    assert!(
        output.lines().any(|line| line == "set keymap vi-insert"),
        "{output:?}"
    );
    assert!(
        output.lines().any(|line| line == "set editing-mode emacs"),
        "{output:?}"
    );

    let mut keymap = KeyMap::emacs_default();
    let mut vars = Variables::default_for_config(&config);
    let mut api = BindApi::with_config(&mut keymap, &mut vars, &config);
    let output = api.apply_builtin_args(&["-m", "emacs-meta", "-V"]).output;
    assert!(
        output
            .lines()
            .any(|line| line == "keymap is set to `emacs-meta'"),
        "{output:?}"
    );
}

#[test]
fn bind_stored_keymap_persists_without_explicit_target() {
    let mut keymap = KeyMap::emacs_default();
    let config = Config::default();
    let mut vars = Variables::default_for_config(&config);
    let mut api = BindApi::with_config(&mut keymap, &mut vars, &config);
    api.apply_line("set keymap vi-insert").unwrap();
    let output = api.apply_builtin_args(&["-v"]).output;
    assert!(
        output.lines().any(|line| line == "set keymap vi-insert"),
        "{output:?}"
    );
}

#[test]
fn bind_vi_default_keymap_is_vi_insert() {
    let config = Config {
        editing_mode: crate::config::EditingMode::Vi,
        ..Config::default()
    };
    let vars = Variables::default_for_config(&config);
    assert_eq!(vars.get("keymap"), Some(&"vi-insert".to_string()));
}

#[test]
fn bind_apply_line_reports_invalid_set_values_like_gnu() {
    let mut keymap = KeyMap::emacs_default();
    let config = Config::default();
    let mut vars = Variables::default_for_config(&config);
    let before_bell = vars.get("bell-style").cloned().unwrap();
    let before_comment = vars.get("comment-begin").cloned().unwrap();
    {
        let mut api = BindApi::with_config(&mut keymap, &mut vars, &config);

        let err = api.apply_line("set bell-style banana").unwrap_err();
        assert_eq!(err.message, "bell-style: could not set value to `banana'");

        let err = api.apply_line("set BELL-STYLE banana").unwrap_err();
        assert_eq!(err.message, "BELL-STYLE: could not set value to `banana'");

        let err = api.apply_line("set nosuch-variable on").unwrap_err();
        assert_eq!(err.message, "nosuch-variable: unknown variable name");

        let err = api.apply_line("set NO-SUCH-VAR on").unwrap_err();
        assert_eq!(err.message, "NO-SUCH-VAR: unknown variable name");

        let err = api.apply_line("set keymap nosuchmap").unwrap_err();
        assert_eq!(err.message, "keymap: could not set value to `nosuchmap'");

        let err = api.apply_line("set editing-mode banana").unwrap_err();
        assert_eq!(err.message, "editing-mode: could not set value to `banana'");

        let err = api.apply_line("set comment-begin").unwrap_err();
        assert_eq!(err.message, "comment-begin: could not set value to `'");
    }
    assert_eq!(vars.get("bell-style").unwrap(), &before_bell);
    assert_eq!(vars.get("comment-begin").unwrap(), &before_comment);
}

#[test]
fn bind_apply_line_accepts_any_boolean_or_numeric_set_value() {
    let mut keymap = KeyMap::emacs_default();
    let config = Config::default();
    let mut vars = Variables::default_for_config(&config);
    {
        let mut api = BindApi::with_config(&mut keymap, &mut vars, &config);
        api.apply_line("set completion-ignore-case on").unwrap();
    }
    assert_eq!(vars["completion-ignore-case"], "on");
    {
        let mut api = BindApi::with_config(&mut keymap, &mut vars, &config);
        api.apply_line("set completion-ignore-case banana").unwrap();
    }
    assert_eq!(vars["completion-ignore-case"], "off");
    {
        let mut api = BindApi::with_config(&mut keymap, &mut vars, &config);
        api.apply_line("set completion-ignore-case").unwrap();
    }
    assert_eq!(vars["completion-ignore-case"], "on");
    {
        let mut api = BindApi::with_config(&mut keymap, &mut vars, &config);
        api.apply_line("set history-size banana").unwrap();
    }
    assert_eq!(vars["history-size"], "0");
}

#[test]
fn bind_set_operand_shares_inputrc_set_grammar() {
    // GNU routes direct `bind` operands and file lines through one parser,
    // so `SET`, extra spaces, and tabs all set the variable.
    for operand in [
        "SET bell-style none",
        "set  bell-style none",
        "set\tbell-style none",
    ] {
        let mut keymap = KeyMap::emacs_default();
        let config = Config::default();
        let mut vars = Variables::default_for_config(&config);
        let mut api = BindApi::with_config(&mut keymap, &mut vars, &config);
        let outcome = api.apply_builtin_args(&[operand]);
        assert!(outcome.success, "{operand:?}");
        assert!(
            outcome.diagnostics.is_empty(),
            "{operand:?}: {:?}",
            outcome.diagnostics
        );
        let reusable = api.apply_builtin_args(&["-v"]).output;
        assert!(
            reusable.lines().any(|line| line == "set bell-style none"),
            "{operand:?}: {reusable:?}"
        );
        assert_eq!(vars["bell-style"], "none");
    }
}

#[test]
fn bind_bare_set_operand_reports_unknown_variable_like_gnu() {
    // GNU `bind 'set'` reports `: unknown variable name`; the shared grammar
    // routes the bare operand there instead of the binding parser.
    let mut keymap = KeyMap::emacs_default();
    let config = Config::default();
    let mut vars = Variables::default_for_config(&config);
    let mut api = BindApi::with_config(&mut keymap, &mut vars, &config);
    let outcome = api.apply_builtin_args(&["set"]);
    assert!(outcome.success);
    assert!(outcome.output.is_empty());
    assert_eq!(outcome.diagnostics.len(), 1);
    assert_eq!(outcome.diagnostics[0].message, ": unknown variable name");
}

#[test]
fn bind_r_accepts_bare_escape_keyseq_like_gnu() {
    // GNU `bind -r '\C-a'` removes the control binding silently.
    let mut keymap = KeyMap::emacs_default();
    let mut vars = Variables::new();
    let mut api = BindApi::with_config(&mut keymap, &mut vars, &Config::default());
    assert!(
        api.apply_builtin_args(&["-q", "beginning-of-line"])
            .output
            .contains("\"\\C-a\"")
    );
    let outcome = api.apply_builtin_args(&["-r", "\\C-a"]);
    assert!(outcome.success);
    assert!(outcome.diagnostics.is_empty(), "{:?}", outcome.diagnostics);
    let query = api.apply_builtin_args(&["-q", "beginning-of-line"]).output;
    assert!(!query.contains("\"\\C-a\""), "{query:?}");
}

#[test]
fn bind_rejected_set_keeps_explicit_keymap_target() {
    let mut keymap = KeyMap::emacs_default();
    let config = Config::default();
    let mut vars = Variables::default_for_config(&config);
    let mut api = BindApi::with_config(&mut keymap, &mut vars, &config);

    let outcome = api.apply_builtin_args(&[
        "-m",
        "vi-insert",
        "set editing-mode banana",
        "\"\\C-o\": abort",
    ]);
    assert!(outcome.success);
    assert!(outcome.output.is_empty());
    assert_eq!(outcome.diagnostics.len(), 1);
    assert_eq!(
        outcome.diagnostics[0].message,
        "editing-mode: could not set value to `banana'"
    );

    let output = api
        .apply_builtin_args(&["-m", "vi-insert", "-q", "abort"])
        .output;
    assert!(
        output.contains("\"\\C-o\""),
        "rejected set must not move the -m target: {output:?}"
    );
}

#[test]
fn bind_m_option_is_invocation_local_for_variables() {
    let mut keymap = KeyMap::emacs_default();
    let config = Config::default();
    let mut vars = Variables::default_for_config(&config);
    let mut api = BindApi::with_config(&mut keymap, &mut vars, &config);

    let first = api.apply_builtin_args(&["-m", "vi-insert", "-v"]).output;
    assert!(
        first.lines().any(|line| line == "set keymap vi-insert"),
        "{first:?}"
    );
    let second = api.apply_builtin_args(&["-v"]).output;
    let keymap_lines: Vec<&str> = second
        .lines()
        .filter(|line| line.starts_with("set keymap "))
        .collect();
    assert_eq!(keymap_lines, vec!["set keymap emacs"], "{second:?}");
}

#[test]
fn bind_set_keymap_line_persists_as_base_target() {
    let mut keymap = KeyMap::emacs_default();
    let config = Config::default();
    let mut vars = Variables::default_for_config(&config);
    let mut api = BindApi::with_config(&mut keymap, &mut vars, &config);
    api.apply_line("set keymap vi-insert").unwrap();
    let output = api.apply_builtin_args(&["-v"]).output;
    assert!(
        output.lines().any(|line| line == "set keymap vi-insert"),
        "{output:?}"
    );
}

#[test]
fn bind_with_target_survives_later_m_invocation() {
    use crate::keymap::KeyMapName;
    let mut keymap = KeyMap::emacs_default();
    let config = Config::default();
    let mut vars = Variables::default_for_config(&config);
    let mut api =
        BindApi::with_config(&mut keymap, &mut vars, &config).with_target(KeyMapName::ViInsert);
    let via_m = api.apply_builtin_args(&["-m", "emacs", "-v"]).output;
    assert!(
        via_m.lines().any(|line| line == "set keymap emacs"),
        "{via_m:?}"
    );
    let restored = api.apply_builtin_args(&["-v"]).output;
    let keymap_lines: Vec<&str> = restored
        .lines()
        .filter(|line| line.starts_with("set keymap "))
        .collect();
    assert_eq!(keymap_lines, vec!["set keymap vi-insert"], "{restored:?}");
}

#[test]
fn bind_m_target_does_not_leak_into_direct_operations() {
    let mut keymap = KeyMap::emacs_default();
    let config = Config::default();
    let mut vars = Variables::default_for_config(&config);
    let mut api = BindApi::with_config(&mut keymap, &mut vars, &config);

    {
        let outcome = api.apply_builtin_args(&["-m", "vi-insert", "-v"]);
        assert!(outcome.success);
        assert!(outcome.diagnostics.is_empty());
    }
    api.apply_line("\"\\C-x\\C-z\": abort").unwrap();
    let emacs_query = api.apply_builtin_args(&["-q", "abort"]).output;
    assert!(
        emacs_query.contains("\\C-x\\C-z"),
        "direct apply_line after -m must bind in the base map: {emacs_query:?}"
    );
    let vi_query = api
        .apply_builtin_args(&["-m", "vi-insert", "-q", "abort"])
        .output;
    assert!(
        !vi_query.contains("\\C-x\\C-z"),
        "the -m map must not receive the direct binding: {vi_query:?}"
    );

    // The restore also holds when the -m invocation exits with an error.
    let mut keymap = KeyMap::emacs_default();
    let mut vars = Variables::default_for_config(&config);
    let mut api = BindApi::with_config(&mut keymap, &mut vars, &config);
    let outcome = api.apply_builtin_args(&["-m", "vi-insert", "-z"]);
    assert!(!outcome.success);
    assert!(outcome.output.is_empty());
    assert_eq!(outcome.diagnostics.len(), 1);
    assert_eq!(outcome.diagnostics[0].message, "-z: invalid option");
    api.apply_line("\"\\C-x\\C-z\": abort").unwrap();
    let emacs_query = api.apply_builtin_args(&["-q", "abort"]).output;
    assert!(
        emacs_query.contains("\\C-x\\C-z"),
        "error-exit -m must not leak either: {emacs_query:?}"
    );
}

#[test]
fn bind_f_missing_file_reports_cannot_read_and_empty_path_is_noop() {
    let mut keymap = KeyMap::emacs_default();
    let config = Config::default();
    let mut vars = Variables::default_for_config(&config);
    let mut api = BindApi::with_config(&mut keymap, &mut vars, &config);

    let unique = std::env::temp_dir().join(format!(
        "sushline-bind-f-test-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir(&unique).unwrap();
    let missing = unique.join("missing.inputrc");
    assert!(!missing.exists());
    let missing = missing.to_str().unwrap();
    let outcome = api.apply_builtin_args(&["-f", missing]);
    assert!(!outcome.success);
    assert!(outcome.output.is_empty());
    assert_eq!(outcome.diagnostics.len(), 1);
    assert_eq!(
        outcome.diagnostics[0].message,
        format!("{missing}: cannot read: No such file or directory")
    );
    let _ = std::fs::remove_dir_all(&unique);
    // GNU treats an empty -f path as a silent no-op.
    let outcome = api.apply_builtin_args(&["-f", ""]);
    assert!(outcome.success);
    assert!(outcome.diagnostics.is_empty());
    assert!(outcome.output.is_empty());
}

#[cfg(unix)]
#[test]
fn bind_f_directory_reports_cannot_read_is_a_directory() {
    let mut keymap = KeyMap::emacs_default();
    let config = Config::default();
    let mut vars = Variables::default_for_config(&config);
    let mut api = BindApi::with_config(&mut keymap, &mut vars, &config);

    let dir = std::env::temp_dir();
    let dir = dir.to_str().unwrap();
    let outcome = api.apply_builtin_args(&["-f", dir]);
    assert!(!outcome.success);
    assert!(outcome.output.is_empty());
    assert_eq!(outcome.diagnostics.len(), 1);
    assert_eq!(
        outcome.diagnostics[0].message,
        format!("{dir}: cannot read: Is a directory")
    );
}

#[test]
fn bind_apply_line_space_terminator_binds_like_colon() {
    let mut keymap = KeyMap::emacs_default();
    let mut vars = Variables::new();
    let mut api = BindApi::with_config(&mut keymap, &mut vars, &Config::default());
    api.apply_line("\"\\C-o\" abort").unwrap();
    let seq = crate::keymap::KeySequence::parse("\"\\C-o\"").unwrap();
    assert!(matches!(
        api.binding_for_key_sequence(&seq),
        Some(crate::keymap::KeyBinding::Command(
            crate::keymap::EditCommand::Abort
        ))
    ));
}

#[test]
fn bind_apply_line_unknown_function_unbinds_silently() {
    let mut keymap = KeyMap::emacs_default();
    let mut vars = Variables::new();
    let mut api = BindApi::with_config(&mut keymap, &mut vars, &Config::default());
    api.apply_line("\"\\C-o\": abort").unwrap();
    let seq = crate::keymap::KeySequence::parse("\"\\C-o\"").unwrap();
    assert!(api.binding_for_key_sequence(&seq).is_some());
    assert!(api.apply_line("\"\\C-o\": nosuchfunc").is_ok());
    assert!(api.binding_for_key_sequence(&seq).is_none());
    // Empty function names unbind the same way.
    api.apply_line("\"\\C-o\": abort").unwrap();
    assert!(api.apply_line("\"\\C-o\": ").is_ok());
    assert!(api.binding_for_key_sequence(&seq).is_none());
}

#[test]
fn bind_f_with_diagnostic_file_still_applies_later_specs() {
    let unique = std::env::temp_dir().join(format!(
        "sushline-bind-f-test-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir(&unique).unwrap();
    let path = unique.join("inputrc");
    std::fs::write(&path, "set nosuchvar on\n\"\\C-p\": abort\n").unwrap();
    let path_str = path.to_str().unwrap().to_string();

    let mut keymap = KeyMap::emacs_default();
    let config = Config::default();
    let mut vars = Variables::default_for_config(&config);
    let mut api = BindApi::with_config(&mut keymap, &mut vars, &config);
    let outcome = api.apply_builtin_args(&["-f", path_str.as_str(), "\"\\C-o\": abort"]);
    // First-error rendering names the file, line, variable and message.
    assert!(outcome.success);
    assert!(outcome.output.is_empty());
    assert_eq!(outcome.diagnostics.len(), 1);
    assert_eq!(
        outcome.diagnostics[0].message,
        format!("{path_str}: line 1: nosuchvar: unknown variable name")
    );
    // The good line in the file and the operand after `-f` still applied.
    let seq_o = crate::keymap::KeySequence::parse("\"\\C-o\"").unwrap();
    let seq_p = crate::keymap::KeySequence::parse("\"\\C-p\"").unwrap();
    assert!(matches!(
        api.binding_for_key_sequence(&seq_o),
        Some(crate::keymap::KeyBinding::Command(
            crate::keymap::EditCommand::Abort
        ))
    ));
    assert!(matches!(
        api.binding_for_key_sequence(&seq_p),
        Some(crate::keymap::KeyBinding::Command(
            crate::keymap::EditCommand::Abort
        ))
    ));
    let _ = std::fs::remove_dir_all(&unique);
}

#[test]
fn bind_f_unreadable_file_halts_later_specs() {
    let unique = std::env::temp_dir().join(format!(
        "sushline-bind-f-test-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir(&unique).unwrap();
    let missing = unique.join("missing.inputrc");
    let missing_str = missing.to_str().unwrap().to_string();

    let mut keymap = KeyMap::emacs_default();
    let config = Config::default();
    let mut vars = Variables::default_for_config(&config);
    let mut api = BindApi::with_config(&mut keymap, &mut vars, &config);
    let outcome = api.apply_builtin_args(&["-f", missing_str.as_str(), "\"\\C-o\": abort"]);
    assert!(!outcome.success);
    assert!(outcome.output.is_empty());
    assert_eq!(outcome.diagnostics.len(), 1);
    assert_eq!(
        outcome.diagnostics[0].message,
        format!("{missing_str}: cannot read: No such file or directory")
    );
    let seq = crate::keymap::KeySequence::parse("\"\\C-o\"").unwrap();
    assert!(!matches!(
        api.binding_for_key_sequence(&seq),
        Some(crate::keymap::KeyBinding::Command(
            crate::keymap::EditCommand::Abort
        ))
    ));
    let _ = std::fs::remove_dir_all(&unique);
}

#[test]
fn bind_query_status_reflects_bindings() {
    // Bash 5.3.0: -q on a bound function succeeds; after -u removes
    // every binding the same query prints "is not bound to any keys."
    // on stdout, reports no diagnostic, and fails; a later -X phase
    // still overwrites that failure with success.
    let mut keymap = KeyMap::emacs_default();
    let config = Config::default();
    let mut vars = Variables::default_for_config(&config);
    let mut api = BindApi::with_config(&mut keymap, &mut vars, &config);
    let outcome = api.apply_builtin_args(&["-q", "abort"]);
    assert!(outcome.success);
    assert!(outcome.diagnostics.is_empty());
    assert!(
        outcome.output.contains("can be invoked via"),
        "{}",
        outcome.output
    );

    let outcome = api.apply_builtin_args(&["-u", "abort"]);
    assert!(outcome.success);
    let outcome = api.apply_builtin_args(&["-q", "abort"]);
    assert!(!outcome.success);
    assert!(outcome.diagnostics.is_empty());
    assert_eq!(outcome.output, "abort is not bound to any keys.\n");

    let outcome = api.apply_builtin_args(&["-q", "abort", "-X"]);
    assert!(outcome.success);
    assert!(outcome.output.contains("abort is not bound to any keys."));
}

#[test]
fn bind_later_phases_overwrite_failed_query_status() {
    // Bash 5.3.0: a successful -r or -X phase overwrites an earlier
    // failed -q/-u status with success, while the diagnostic remains;
    // the standalone failed query remains a failure.
    let mut keymap = KeyMap::emacs_default();
    let config = Config::default();
    let mut vars = Variables::default_for_config(&config);
    let mut api = BindApi::with_config(&mut keymap, &mut vars, &config);
    let outcome = api.apply_builtin_args(&["-q", "nosuchfunction", "-r", r#""\C-a""#]);
    assert!(outcome.success);
    assert_eq!(outcome.diagnostics.len(), 1);
    assert_eq!(
        outcome.diagnostics[0].message,
        "`nosuchfunction': unknown function name"
    );

    let mut keymap = KeyMap::emacs_default();
    let config = Config::default();
    let mut vars = Variables::default_for_config(&config);
    let mut api = BindApi::with_config(&mut keymap, &mut vars, &config);
    let outcome = api.apply_builtin_args(&["-q", "nosuchfunction", "-X"]);
    assert!(outcome.success);
    assert_eq!(outcome.diagnostics.len(), 1);

    let mut keymap = KeyMap::emacs_default();
    let config = Config::default();
    let mut vars = Variables::default_for_config(&config);
    let mut api = BindApi::with_config(&mut keymap, &mut vars, &config);
    let outcome = api.apply_builtin_args(&["-u", "nosuchfunction", "-r", r#""\C-a""#]);
    assert!(outcome.success);
    assert_eq!(outcome.diagnostics.len(), 1);

    let mut keymap = KeyMap::emacs_default();
    let config = Config::default();
    let mut vars = Variables::default_for_config(&config);
    let mut api = BindApi::with_config(&mut keymap, &mut vars, &config);
    let outcome = api.apply_builtin_args(&["-q", "nosuchfunction"]);
    assert!(!outcome.success);
}

#[test]
fn bind_f_with_diagnostics_still_queries_loaded_bindings() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("inputrc");
    std::fs::write(
        &path,
        "set nosuchvar on\n\"\\C-x\\C-a\": abort\nx-y: abort\n",
    )
    .unwrap();
    let path_str = path.to_str().unwrap().to_string();

    let mut keymap = KeyMap::emacs_default();
    let config = Config::default();
    let mut vars = Variables::default_for_config(&config);
    let mut api = BindApi::with_config(&mut keymap, &mut vars, &config);
    let outcome = api.apply_builtin_args(&["-q", "abort", "-f", path_str.as_str()]);
    assert!(outcome.success);
    assert_eq!(outcome.diagnostics.len(), 2);
    assert_eq!(
        outcome.diagnostics[0].message,
        format!("{path_str}: line 1: nosuchvar: unknown variable name")
    );
    assert_eq!(
        outcome.diagnostics[1].message,
        format!("{path_str}: line 3: x-y: unknown key modifier")
    );
    // The query runs after the file load, so its output already lists
    // the newly bound key.
    let after = api.apply_builtin_args(&["-q", "abort"]);
    assert!(after.success);
    assert!(after.diagnostics.is_empty());
    assert_eq!(outcome.output, after.output);
    assert!(
        outcome.output.contains("\"\\C-x\\C-a\""),
        "{output:?}",
        output = outcome.output
    );
    let seq = crate::keymap::KeySequence::parse("\"\\C-x\\C-a\"").unwrap();
    assert!(matches!(
        api.binding_for_key_sequence(&seq),
        Some(crate::keymap::KeyBinding::Command(
            crate::keymap::EditCommand::Abort
        ))
    ));

    // An unreadable file still halts the query with no output.
    let outcome = api.apply_builtin_args(&["-q", "abort", "-f", "/nonexistent-definitely-missing"]);
    assert!(!outcome.success);
    assert!(outcome.output.is_empty());
    assert_eq!(outcome.diagnostics.len(), 1);
    assert_eq!(
        outcome.diagnostics[0].message,
        "/nonexistent-definitely-missing: cannot read: No such file or directory"
    );
}

#[test]
fn bind_f_with_m_vi_insert_installs_in_vi_insert_only() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("inputrc");
    std::fs::write(&path, "\"\\C-x\\C-a\": abort\n").unwrap();
    let path_str = path.to_str().unwrap().to_string();

    let mut keymap = KeyMap::emacs_default();
    let mut vars = Variables::new();
    let mut api = BindApi::with_config(&mut keymap, &mut vars, &Config::default());
    let outcome = api.apply_builtin_args(&["-m", "vi-insert", "-f", path_str.as_str()]);
    assert!(outcome.success);
    assert!(outcome.diagnostics.is_empty());

    let in_vi = api.apply_builtin_args(&["-m", "vi-insert", "-q", "abort"]);
    assert!(in_vi.output.contains("\\C-x\\C-a"), "{}", in_vi.output);
    let in_emacs = api.apply_builtin_args(&["-q", "abort"]);
    assert!(
        !in_emacs.output.contains("\\C-x\\C-a"),
        "{}",
        in_emacs.output
    );
}

#[test]
fn bind_f_without_m_installs_in_emacs_only() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("inputrc");
    std::fs::write(&path, "\"\\C-x\\C-a\": abort\n").unwrap();
    let path_str = path.to_str().unwrap().to_string();

    let mut keymap = KeyMap::emacs_default();
    let mut vars = Variables::new();
    let mut api = BindApi::with_config(&mut keymap, &mut vars, &Config::default());
    let outcome = api.apply_builtin_args(&["-f", path_str.as_str()]);
    assert!(outcome.success);
    assert!(outcome.diagnostics.is_empty());

    let in_emacs = api.apply_builtin_args(&["-q", "abort"]);
    assert!(
        in_emacs.output.contains("\\C-x\\C-a"),
        "{}",
        in_emacs.output
    );
    let in_vi = api.apply_builtin_args(&["-m", "vi-insert", "-q", "abort"]);
    assert!(!in_vi.output.contains("\\C-x\\C-a"), "{}", in_vi.output);
}

#[test]
fn bind_f_without_m_adopts_in_file_keymap_as_subsequent_target() {
    // Without `-m`, the file's final `set keymap` becomes the
    // invocation's subsequent target, matching Bash: a later plain
    // `-q` queries the file's map, not the pre-invocation one.
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("inputrc");
    std::fs::write(&path, "set keymap vi-insert\n\"\\C-x\\C-a\": abort\n").unwrap();
    let path_str = path.to_str().unwrap().to_string();

    let mut keymap = KeyMap::emacs_default();
    let mut vars = Variables::new();
    let mut api = BindApi::with_config(&mut keymap, &mut vars, &Config::default());
    let outcome = api.apply_builtin_args(&["-f", path_str.as_str()]);
    assert!(outcome.success);
    assert!(outcome.diagnostics.is_empty());

    let in_vi = api.apply_builtin_args(&["-m", "vi-insert", "-q", "abort"]);
    assert!(in_vi.output.contains("\\C-x\\C-a"), "{}", in_vi.output);
    // The plain query now follows the file's selection into vi-insert.
    let subsequent = api.apply_builtin_args(&["-q", "abort"]);
    assert!(subsequent.success);
    assert_eq!(subsequent.output, in_vi.output);
    // The pre-invocation map itself is untouched.
    let in_emacs = api.apply_builtin_args(&["-m", "emacs", "-q", "abort"]);
    assert!(
        !in_emacs.output.contains("\\C-x\\C-a"),
        "{}",
        in_emacs.output
    );
}

/// Seed three maps with distinct `abort` keys so `-q abort` output
/// identifies the queried map, then load a file that starts in the
/// seeded map and selects `vi-command` mid-file.
fn seed_third_map_abort_bindings(api: &mut BindApi) {
    for (map, key) in [
        ("emacs", "\"\\C-x\\C-a\": abort"),
        ("vi-insert", "\"\\C-x\\C-b\": abort"),
        ("vi-command", "\"\\C-x\\C-c\": abort"),
    ] {
        let outcome = api.apply_builtin_args(&["-m", map, key]);
        assert!(outcome.success, "{map}");
        assert!(outcome.diagnostics.is_empty(), "{map}");
    }
}

fn write_third_map_inputrc(dir: &tempfile::TempDir) -> String {
    let path = dir.path().join("inputrc");
    std::fs::write(
        &path,
        "\"\\C-x\\C-d\": abort\nset keymap vi-command\n\"\\C-x\\C-e\": abort\n",
    )
    .unwrap();
    path.to_str().unwrap().to_string()
}

#[test]
fn bind_f_with_m_keeps_later_phases_on_final_map_but_restores_target() {
    // Start map A (emacs), `-m` target B (vi-insert), file selects C
    // (vi-command). The in-invocation `-q` reports C's bindings, while
    // the next plain `-q` is back on A.
    let dir = tempfile::tempdir().unwrap();
    let path_str = write_third_map_inputrc(&dir);

    let mut keymap = KeyMap::emacs_default();
    let mut vars = Variables::new();
    let mut api = BindApi::with_config(&mut keymap, &mut vars, &Config::default());
    seed_third_map_abort_bindings(&mut api);

    // The file's first binding lands in the seeded map B.
    let outcome =
        api.apply_builtin_args(&["-m", "vi-insert", "-f", path_str.as_str(), "-q", "abort"]);
    assert!(outcome.success, "{:?}", outcome.diagnostics);
    assert!(outcome.diagnostics.is_empty());
    assert!(
        outcome.output.contains("\\C-x\\C-c"),
        "seeded C binding missing: {}",
        outcome.output
    );
    assert!(
        outcome.output.contains("\\C-x\\C-e"),
        "file C binding missing: {}",
        outcome.output
    );
    assert!(
        !outcome.output.contains("\\C-x\\C-b"),
        "seeded B binding leaked into C query: {}",
        outcome.output
    );
    assert!(
        !outcome.output.contains("\\C-x\\C-d"),
        "seeded-map file binding leaked into C query: {}",
        outcome.output
    );

    // The editing map stays on the start map: `-f` never changes `current`.
    drop(api);
    assert_eq!(
        keymap.current(),
        &crate::keymap::KeyMapName::EmacsStandard,
        "editing map must stay unchanged by -f with -m",
    );
    // After the invocation a fresh handle is back on A (emacs).
    let mut fresh = BindApi::with_config(&mut keymap, &mut vars, &Config::default());
    let after = fresh.apply_builtin_args(&["-q", "abort"]);
    assert!(after.success);
    assert!(
        after.output.contains("\\C-x\\C-a"),
        "expected emacs target after -m invocation: {}",
        after.output
    );
    assert!(
        !after.output.contains("\\C-x\\C-e"),
        "file C binding leaked past -m invocation: {}",
        after.output
    );
}

#[test]
fn bind_f_without_m_keeps_later_phases_and_subsequent_target_on_final_map() {
    // No `-m`: the file's first binding lands in A (emacs) and its
    // final `set keymap vi-command` governs both the in-invocation
    // `-q` and the subsequent plain `-q`.
    let dir = tempfile::tempdir().unwrap();
    let path_str = write_third_map_inputrc(&dir);

    let mut keymap = KeyMap::emacs_default();
    let mut vars = Variables::new();
    let mut api = BindApi::with_config(&mut keymap, &mut vars, &Config::default());
    seed_third_map_abort_bindings(&mut api);

    let outcome = api.apply_builtin_args(&["-f", path_str.as_str(), "-q", "abort"]);
    assert!(outcome.success, "{:?}", outcome.diagnostics);
    assert!(outcome.diagnostics.is_empty());
    assert!(
        outcome.output.contains("\\C-x\\C-c"),
        "seeded C binding missing: {}",
        outcome.output
    );
    assert!(
        outcome.output.contains("\\C-x\\C-e"),
        "file C binding missing: {}",
        outcome.output
    );
    assert!(
        !outcome.output.contains("\\C-x\\C-a"),
        "start-map binding leaked into C query: {}",
        outcome.output
    );
    assert!(
        !outcome.output.contains("\\C-x\\C-d"),
        "start-map file binding leaked into C query: {}",
        outcome.output
    );

    // The editing map stays on the start map: `-f` adoption must not
    // change `current`; only the persistent bind target moves.
    drop(api);
    assert_eq!(
        keymap.current(),
        &crate::keymap::KeyMapName::EmacsStandard,
        "editing map must stay unchanged by -f adoption",
    );
    // After the invocation a fresh handle adopts the file's C (vi-command).
    let mut fresh = BindApi::with_config(&mut keymap, &mut vars, &Config::default());
    let after = fresh.apply_builtin_args(&["-q", "abort"]);
    assert!(after.success);
    assert_eq!(after.output, outcome.output);
}

#[test]
fn bind_f_with_m_restores_bind_target_after_editing_mode_change() {
    // A `-f` file containing `set editing-mode vi` rewrites the persistent
    // bind target: `apply_variable` reaches `set_current`, which syncs
    // `bind_target` alongside `current`. With `-m` the seeded target is
    // temporary context, so the in-invocation `-q` still reports the
    // file's final map while a fresh handle queries the pre-invocation
    // (emacs) map, like Bash.
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("inputrc");
    std::fs::write(&path, "set editing-mode vi\n\"\\C-x\\C-d\": abort\n").unwrap();
    let path_str = path.to_str().unwrap().to_string();

    let mut keymap = KeyMap::emacs_default();
    let mut vars = Variables::new();
    let mut api = BindApi::with_config(&mut keymap, &mut vars, &Config::default());
    seed_third_map_abort_bindings(&mut api);

    let outcome =
        api.apply_builtin_args(&["-m", "vi-insert", "-f", path_str.as_str(), "-q", "abort"]);
    assert!(outcome.success, "{:?}", outcome.diagnostics);
    assert!(outcome.diagnostics.is_empty());
    assert!(
        outcome.output.contains("\\C-x\\C-b"),
        "seeded vi-insert binding missing: {}",
        outcome.output
    );
    assert!(
        outcome.output.contains("\\C-x\\C-d"),
        "file vi-insert binding missing: {}",
        outcome.output
    );
    assert!(
        !outcome.output.contains("\\C-x\\C-a"),
        "emacs binding leaked into vi-insert query: {}",
        outcome.output
    );

    // The editing map follows `set editing-mode` (pre-existing behavior);
    // only the persistent bind target is restored.
    drop(api);
    assert_eq!(
        keymap.current(),
        &crate::keymap::KeyMapName::ViInsert,
        "editing map must follow set editing-mode",
    );
    // After the invocation a fresh handle is back on emacs.
    let mut fresh = BindApi::with_config(&mut keymap, &mut vars, &Config::default());
    let after = fresh.apply_builtin_args(&["-q", "abort"]);
    assert!(after.success);
    assert!(
        after.output.contains("\\C-x\\C-a"),
        "expected emacs target after -m editing-mode load: {}",
        after.output
    );
    assert!(
        !after.output.contains("\\C-x\\C-b"),
        "vi-insert binding leaked past -m invocation: {}",
        after.output
    );
    assert!(
        !after.output.contains("\\C-x\\C-d"),
        "file binding leaked past -m invocation: {}",
        after.output
    );
}
#[test]
fn bind_m_operand_editing_mode_keeps_subsequent_target_like_bash() {
    // `bind -m vi-insert 'set editing-mode vi'` must not leak the
    // editing-mode change into the persistent bind target: the operand
    // governs later operands in the same invocation via `target_map`,
    // while a fresh handle and the same handle's subsequent query stay
    // on the pre-invocation (emacs) map, like Bash. The editing map
    // (`current`) still follows `set editing-mode`; only the bind target
    // is scoped.
    let mut keymap = KeyMap::emacs_default();
    let mut vars = Variables::new();
    let mut api = BindApi::with_config(&mut keymap, &mut vars, &Config::default());
    seed_third_map_abort_bindings(&mut api);

    let outcome = api.apply_builtin_args(&[
        "-m",
        "vi-insert",
        "set editing-mode vi",
        "\"\\C-x\\C-d\": abort",
    ]);
    assert!(outcome.success, "{:?}", outcome.diagnostics);
    assert!(outcome.diagnostics.is_empty());

    // The later operand bound in the invocation's vi-insert map.
    let in_vi = api.apply_builtin_args(&["-m", "vi-insert", "-q", "abort"]);
    assert!(in_vi.success);
    assert!(
        in_vi.output.contains("\\C-x\\C-b"),
        "seeded vi-insert binding missing: {}",
        in_vi.output
    );
    assert!(
        in_vi.output.contains("\\C-x\\C-d"),
        "operand binding missed the invocation map: {}",
        in_vi.output
    );
    assert!(
        !in_vi.output.contains("\\C-x\\C-a"),
        "emacs binding leaked into vi-insert query: {}",
        in_vi.output
    );

    // The same handle's subsequent plain query is back on emacs.
    let after = api.apply_builtin_args(&["-q", "abort"]);
    assert!(after.success);
    assert!(
        after.output.contains("\\C-x\\C-a"),
        "expected emacs target after -m operand: {}",
        after.output
    );
    assert!(
        !after.output.contains("\\C-x\\C-b"),
        "vi-insert binding leaked past -m invocation: {}",
        after.output
    );
    assert!(
        !after.output.contains("\\C-x\\C-d"),
        "operand binding leaked past -m invocation: {}",
        after.output
    );

    // The editing map follows `set editing-mode`; only the persistent
    // bind target is scoped.
    drop(api);
    assert_eq!(
        keymap.current(),
        &crate::keymap::KeyMapName::ViInsert,
        "editing map must follow set editing-mode",
    );
    // A fresh handle is back on emacs.
    let mut fresh = BindApi::with_config(&mut keymap, &mut vars, &Config::default());
    let fresh_after = fresh.apply_builtin_args(&["-q", "abort"]);
    assert!(fresh_after.success);
    assert!(
        fresh_after.output.contains("\\C-x\\C-a"),
        "expected emacs target in fresh handle: {}",
        fresh_after.output
    );
    assert!(
        !fresh_after.output.contains("\\C-x\\C-b"),
        "vi-insert binding leaked into fresh handle: {}",
        fresh_after.output
    );
    assert!(
        !fresh_after.output.contains("\\C-x\\C-d"),
        "operand binding leaked into fresh handle: {}",
        fresh_after.output
    );
}

#[test]
fn bind_m_operand_keymap_keeps_subsequent_target_like_bash() {
    // `bind -m vi-insert 'set keymap vi-command'` governs later operands
    // in the same invocation but must not persist as the subsequent
    // target: plain queries stay on emacs, like Bash.
    let mut keymap = KeyMap::emacs_default();
    let mut vars = Variables::new();
    let mut api = BindApi::with_config(&mut keymap, &mut vars, &Config::default());
    seed_third_map_abort_bindings(&mut api);

    let outcome = api.apply_builtin_args(&[
        "-m",
        "vi-insert",
        "set keymap vi-command",
        "\"\\C-x\\C-e\": abort",
    ]);
    assert!(outcome.success, "{:?}", outcome.diagnostics);
    assert!(outcome.diagnostics.is_empty());

    // The later operand bound in the invocation's vi-command map.
    let in_vicmd = api.apply_builtin_args(&["-m", "vi-command", "-q", "abort"]);
    assert!(in_vicmd.success);
    assert!(
        in_vicmd.output.contains("\\C-x\\C-c"),
        "seeded vi-command binding missing: {}",
        in_vicmd.output
    );
    assert!(
        in_vicmd.output.contains("\\C-x\\C-e"),
        "operand binding missed the invocation map: {}",
        in_vicmd.output
    );

    // The same handle's subsequent plain query is back on emacs.
    let after = api.apply_builtin_args(&["-q", "abort"]);
    assert!(after.success);
    assert!(
        after.output.contains("\\C-x\\C-a"),
        "expected emacs target after -m operand: {}",
        after.output
    );
    assert!(
        !after.output.contains("\\C-x\\C-e"),
        "operand binding leaked past -m invocation: {}",
        after.output
    );

    // A fresh handle is back on emacs.
    drop(api);
    let mut fresh = BindApi::with_config(&mut keymap, &mut vars, &Config::default());
    let fresh_after = fresh.apply_builtin_args(&["-q", "abort"]);
    assert!(fresh_after.success);
    assert!(
        fresh_after.output.contains("\\C-x\\C-a"),
        "expected emacs target in fresh handle: {}",
        fresh_after.output
    );
    assert!(
        !fresh_after.output.contains("\\C-x\\C-e"),
        "operand binding leaked into fresh handle: {}",
        fresh_after.output
    );
}

#[test]
fn public_unbind_key_keeps_the_general_key_grammar() {
    // The public unbind_key shares bind_application_command's key
    // grammar (`C-a` names control-A); the rl_parse_keyseq grammar
    // belongs only to the `bind -r` operand boundary.
    let mut keymap = KeyMap::emacs_default();
    let mut vars = Variables::new();
    let mut api = BindApi::with_config(&mut keymap, &mut vars, &Config::default());
    api.bind_application_command("C-a", "cmd").unwrap();
    assert!(api.unbind_key("C-a").unwrap());
    assert_eq!(api.print(BindQuery::PrintApplicationCommandsReusable), "");

    api.bind_application_command("C-a", "cmd").unwrap();
    assert!(api.unbind_application_command("C-a").unwrap());
    assert_eq!(api.print(BindQuery::PrintApplicationCommandsReusable), "");
}

#[test]
fn bind_r_silently_recovers_incomplete_escapes() {
    let cases = [
        (r"\", r#""\\""#),
        (r"\M-", r#""\200""#),
        (r#""\M-""#, r#""\"\e\"""#),
        (r"\C-", r#""\C-@""#),
    ];
    for (operand, removed) in cases {
        assert!(KeySequence::parse_keyseq(operand).is_err());
        let mut keymap = KeyMap::emacs_default();
        let mut vars = Variables::new();
        let mut api = BindApi::with_config(&mut keymap, &mut vars, &Config::default());
        api.apply_line("set convert-meta on").unwrap();
        for (_, key) in cases {
            api.apply_line(&format!("{key}: abort")).unwrap();
        }
        let outcome = api.apply_builtin_args(&["-r", operand]);
        assert!(
            outcome.success && outcome.diagnostics.is_empty(),
            "{operand:?}"
        );
        for (_, key) in cases {
            assert_eq!(
                api.unbind_key(key).unwrap(),
                key != removed,
                "{operand:?}: {key}"
            );
        }
    }
}

#[test]
fn bind_r_recovers_nested_modifiers_as_one_byte_before_meta_conversion() {
    for mode in ["off", "on"] {
        for (operand, high, esc) in [
            (r"\M-\C-", r"\200", r"\e\C-@"),
            (r"\C-\M-", r"\200", r"\e\C-@"),
            (r"\M-\M-", r"\200", r"\e\C-@"),
            (r"\M-\", r"\334", r"\e\134"),
            (r#""\M-\C-""#, r"\042\202", r"\042\e\002"),
            (r#""\C-\M-""#, r"\042\202", r"\042\e\002"),
            (r#""\M-\M-""#, r"\042\242", r"\042\e\042"),
            (r#""\M-\""#, r"\042\242", r"\042\e\042"),
        ] {
            let mut keymap = KeyMap::emacs_default();
            let mut vars = Variables::new();
            let mut api = BindApi::with_config(&mut keymap, &mut vars, &Config::default());
            api.apply_line("set convert-meta off").unwrap();
            for key in [high, esc] {
                api.apply_line(&format!(r#""{key}": abort"#)).unwrap();
            }
            api.apply_line(&format!("set convert-meta {mode}")).unwrap();
            let outcome = api.apply_builtin_args(&["-r", operand]);
            assert!(outcome.success && outcome.diagnostics.is_empty());
            let remove_esc = mode == "on" && !operand.ends_with('-');
            for key in [high, esc] {
                assert_eq!(
                    api.unbind_key(&format!(r#""{key}""#)).unwrap(),
                    (key == high) == remove_esc,
                    "{mode} {operand:?}: {key}"
                );
            }
        }
    }
}

#[test]
fn bind_r_complete_meta_respects_convert_meta() {
    // Complete `\M-x` operands honor `convert-meta` at the `-r` boundary:
    // off targets raw high-bit bytes, on targets the ESC prefix. Both
    // spellings (bare `\M-a` and quoted `"\M-a"`) share the `parse_keyseq`
    // grammar; only the Meta encoding changes.
    for operand in [r"\M-a", r#""\M-a""#] {
        for (mode, remaining) in [("off", r#""\ea""#), ("on", r#""\341""#)] {
            let mut keymap = KeyMap::emacs_default();
            let mut vars = Variables::new();
            let mut api = BindApi::with_config(&mut keymap, &mut vars, &Config::default());
            api.apply_line("set convert-meta off").unwrap();
            api.apply_builtin_args(&["-u", "abort"]);
            api.apply_line(r#""\341": abort"#).unwrap();
            api.apply_line(r#""\ea": abort"#).unwrap();
            api.apply_line(&format!("set convert-meta {mode}")).unwrap();
            let outcome = api.apply_builtin_args(&["-r", operand]);
            assert!(
                outcome.success && outcome.diagnostics.is_empty() && outcome.output.is_empty(),
                "{mode} {operand:?}: {outcome:?}"
            );
            let query = api.apply_builtin_args(&["-q", "abort"]);
            assert!(query.success && query.diagnostics.is_empty());
            assert_eq!(
                query.output,
                format!("abort can be invoked via {remaining}.\n"),
                "{mode} {operand:?}"
            );
            let listing = api.apply_builtin_args(&["-P", "abort"]);
            assert!(listing.success && listing.diagnostics.is_empty());
            assert_eq!(
                listing.output,
                format!("abort can be found on {remaining}.\n"),
                "{mode} {operand:?}"
            );
        }
    }
}

#[test]
fn bind_r_complete_nested_meta_respects_convert_meta() {
    // Nested complete forms (`\M-\C-a`) combine modifiers before the
    // `convert-meta` encoding, like the incomplete-operand recovery path:
    // off targets one raw byte, on targets the ESC prefix.
    for operand in [r"\M-\C-a", r#""\M-\C-a""#] {
        for (mode, remaining) in [("off", r#""\e\C-a""#), ("on", r#""\201""#)] {
            let mut keymap = KeyMap::emacs_default();
            let mut vars = Variables::new();
            let mut api = BindApi::with_config(&mut keymap, &mut vars, &Config::default());
            api.apply_line("set convert-meta off").unwrap();
            api.apply_builtin_args(&["-u", "abort"]);
            api.apply_line(r#""\201": abort"#).unwrap();
            api.apply_line(r#""\e\C-a": abort"#).unwrap();
            api.apply_line(&format!("set convert-meta {mode}")).unwrap();
            let outcome = api.apply_builtin_args(&["-r", operand]);
            assert!(
                outcome.success && outcome.diagnostics.is_empty() && outcome.output.is_empty(),
                "{mode} {operand:?}: {outcome:?}"
            );
            let query = api.apply_builtin_args(&["-q", "abort"]);
            assert!(query.success && query.diagnostics.is_empty());
            assert_eq!(
                query.output,
                format!("abort can be invoked via {remaining}.\n"),
                "{mode} {operand:?}"
            );
            let listing = api.apply_builtin_args(&["-P", "abort"]);
            assert!(listing.success && listing.diagnostics.is_empty());
            assert_eq!(
                listing.output,
                format!("abort can be found on {remaining}.\n"),
                "{mode} {operand:?}"
            );
        }
    }
}
