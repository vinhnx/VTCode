    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn monitor_renders_fed_output_without_a_shell_process() {
        let size = PtySize { rows: 4, cols: 40, pixel_width: 0, pixel_height: 0 };
        let mut tab = TerminalTab::monitor(size, List::from(&Colors::default()));
        assert!(!tab.has_process(), "a monitor owns no shell");
        let drain = tab.feed_output("live output from the agent PTY\n");
        assert!(drain.changed);
        let rendered = tab
            .display_rows()
            .iter()
            .map(|row| row.iter().map(|run| run.text.as_str()).collect::<String>())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(rendered.contains("live output from the agent PTY"), "{rendered}");
    }

    #[test]
    fn display_rows_are_memoized_until_grid_or_palette_changes() {
        let size = PtySize { rows: 4, cols: 40, pixel_width: 0, pixel_height: 0 };
        let mut tab = TerminalTab::monitor(size, List::from(&Colors::default()));
        let rows = tab.display_rows();
        assert_eq!(rows.len(), 4);
        drop(rows);
        assert!(tab.display_rows_are_cached(), "first projection is cached");
        let snapshot = tab.display_rows().clone();
        assert_eq!(snapshot, *tab.display_rows(), "an unchanged grid reuses the projection");

        let _drain = tab.feed_output("hello\r\n");
        assert!(!tab.display_rows_are_cached(), "output invalidates the projection");
        let _ = tab.display_rows();
        assert!(tab.display_rows_are_cached(), "the new revision is cached");

        tab.set_palette(List::from(&Colors::default()));
        assert!(!tab.display_rows_are_cached(), "palette changes invalidate the projection");
    }

    #[test]
    fn monitor_aligns_line_feeds_and_preserves_carriage_return_updates() {
        let size = PtySize { rows: 5, cols: 40, pixel_width: 0, pixel_height: 0 };
        let mut tab = TerminalTab::monitor(size, List::from(&Colors::default()));
        let _ = tab.feed_output("first line\nsecond");
        let _ = tab.feed_output(" line\r\nprogress 10%\rprogress 90%\nlast");
        let rows: Vec<String> = tab
            .display_rows()
            .iter()
            .map(|row| row.iter().map(|run| run.text.as_str()).collect())
            .collect();
        assert_eq!(rows[0].trim_end(), "first line");
        assert_eq!(rows[1].trim_end(), "second line");
        assert_eq!(rows[2].trim_end(), "progress 90%");
        assert_eq!(rows[3].trim_end(), "last");
    }

    #[test]
    fn terminal_tab_denies_clipboard_escape_sequences_but_preserves_bell() {
        let mut screen = TerminalScreen::new(8, 2, 10);
        let events = screen.process(b"\x1b]52;c;SGVsbG8=\x07\x1b]52;c;?\x07\x07");
        assert!(events.iter().any(|event| matches!(event, RioEvent::ClipboardStore(..))));
        assert!(events.iter().any(|event| matches!(event, RioEvent::ClipboardLoad(..))));
        assert!(
            events
                .iter()
                .filter(|event| matches!(event, RioEvent::ClipboardStore(..) | RioEvent::ClipboardLoad(..)))
                .all(|event| !may_forward_to_view(event))
        );
        assert!(
            events
                .iter()
                .any(|event| matches!(event, RioEvent::Bell(..)) && may_forward_to_view(event))
        );
    }

    #[test]
    fn terminal_drain_routes_every_probe_exactly_once() {
        // (hostile bytes, witness that the probe parsed)
        type ProbeWitness = fn(&RioEvent) -> bool;
        let probes: &[(&[u8], ProbeWitness)] = &[
            (b"\x1b]52;c;SGVsbG8=\x07", |event| matches!(event, RioEvent::ClipboardStore(..))),
            (b"\x1b]52;c;?\x07", |event| matches!(event, RioEvent::ClipboardLoad(..))),
            (b"\x1b[6n", |event| matches!(event, RioEvent::PtyWrite(..))),
            (b"\x1b[14t", |event| matches!(event, RioEvent::TextAreaSizeRequest(..))),
            (b"\x1b]4;1;?\x07", |event| matches!(event, RioEvent::ColorRequest(..))),
            (b"\x07", |event| matches!(event, RioEvent::Bell(..))),
            (b"\x1b]2;owned-title\x07", |event| matches!(event, RioEvent::Title(..))),
            (b"\x1b]7;file:///etc\x07", |event| matches!(event, RioEvent::CurrentDirectoryChanged(..))),
        ];
        let palette = List::from(&Colors::default());
        for (bytes, witness) in probes {
            let mut screen = TerminalScreen::new(8, 2, 10);
            let events = screen.process(bytes);
            assert!(events.iter().any(witness), "probe parsed nothing: {bytes:?}");
            for event in &events {
                let replied = terminal_reply(event, PtySize::default(), &screen, &palette).is_some();
                let forwarded = may_forward_to_view(event);
                match event {
                    // Clipboard never touches the view or the PTY: dropped.
                    RioEvent::ClipboardStore(..) | RioEvent::ClipboardLoad(..) => {
                        assert!(!replied && !forwarded, "{event:?} must be dropped");
                    }
                    // Device/color/size queries answer to the PTY only.
                    RioEvent::PtyWrite(..) | RioEvent::TextAreaSizeRequest(..) | RioEvent::ColorRequest(..) => {
                        assert!(replied && !forwarded, "{event:?} must reply without forwarding");
                    }
                    // Bells, titles, cwd: view-bound only (the pump drops them today).
                    _ => assert!(!replied && forwarded, "{event:?} must forward without replying"),
                }
            }
        }
    }

    #[test]
    fn terminal_answers_program_status_queries_and_consumes_reports() {
        let mut screen = TerminalScreen::new(80, 24, 10);
        screen.enable_program_status();
        let palette = List::from(&Colors::default());
        let size = PtySize::default();

        // Feature query answers to the PTY only, with the fixed state/kind
        // list (never anything a program reported).
        let events = screen.process(b"\x1b]7501;?\x07");
        assert_eq!(events.len(), 1, "query must answer exactly once: {events:?}");
        let reply = terminal_reply(&events[0], size, &screen, &palette).expect("query must reply");
        assert_eq!(reply, "\x1b]7501;?:states=idle,working,done,blocked,error:kinds=permission,question,auth\x07");
        assert!(!may_forward_to_view(&events[0]), "reply must not reach the view");

        // A validated report is consumed into the tab store: no PTY reply,
        // no view event. Both terminators parse.
        for bytes in [
            &b"\x1b]7501;state=working:app=demo:msg=V29ya2luZw==\x1b\\"[..],
            &b"\x1b]7501;state=blocked:kind=permission:app=demo\x07"[..],
        ] {
            let events = screen.process(bytes);
            assert_eq!(events.len(), 1, "report must surface exactly once: {bytes:?}");
            assert!(
                matches!(events[0], RioEvent::ProgramStatus(rio_vt::event::ProgramStatusEvent::Report(_))),
                "{:?} must be a status report",
                events[0]
            );
            assert_eq!(terminal_reply(&events[0], size, &screen, &palette), None);
            assert!(!may_forward_to_view(&events[0]), "reports never reach the view");
        }

        // Unknown states are rejected whole: nothing surfaces.
        assert!(screen.process(b"\x1b]7501;state=bogus\x07").is_empty());

        // Lifecycle events follow the same consumed path.
        let events = screen.process(b"\x1b]133;A\x07");
        let lifecycle: Vec<_> = events
            .iter()
            .filter(|event| matches!(event, RioEvent::ProgramStatus(_)))
            .collect();
        assert!(
            lifecycle
                .iter()
                .any(|event| matches!(event, RioEvent::ProgramStatus(rio_vt::event::ProgramStatusEvent::PromptStart))),
            "prompt must retire transient records: {events:?}"
        );
        assert!(
            lifecycle
                .iter()
                .all(|event| terminal_reply(event, size, &screen, &palette).is_none() && !may_forward_to_view(event)),
            "lifecycle stays off the view and the PTY: {events:?}"
        );
        let events = screen.process(b"\x1bc");
        assert!(
            events
                .iter()
                .any(|event| matches!(event, RioEvent::ProgramStatus(rio_vt::event::ProgramStatusEvent::Reset))),
            "RIS must drop every record: {events:?}"
        );
    }

    #[test]
    fn terminal_parses_vtcode_own_emitter_reports_losslessly() {
        // Cross-crate interop pin: bytes from vtcode-commons' encoder must
        // survive a real terminal parser with every field intact, so emitter
        // and consumer cannot drift apart unnoticed.
        use rio_vt::event::{BlockedKind, ProgramState, ProgramStatusEvent};
        use vtcode_commons::program_status::{InteractionKind, ProgramState as EmitState, encode_clear, encode_report};

        let mut screen = TerminalScreen::new(80, 24, 10);
        screen.enable_program_status();
        let wire = encode_report(
            "tsession/tchild",
            EmitState::Blocked,
            Some(InteractionKind::Permission),
            Some(40),
            "VT Code",
            "Waiting for permission",
        )
        .expect("encoder must accept protocol-shaped input");
        let events = screen.process(wire.as_bytes());
        assert_eq!(events.len(), 1, "one report in, one report out: {events:?}");
        match &events[0] {
            RioEvent::ProgramStatus(ProgramStatusEvent::Report(parsed)) => {
                assert_eq!(parsed.state, ProgramState::Blocked);
                assert_eq!(parsed.kind, Some(BlockedKind::Permission));
                assert_eq!(parsed.app.as_deref(), Some("vtcode"));
                assert_eq!(parsed.title.as_deref(), Some("VT Code"));
                assert_eq!(parsed.msg.as_deref(), Some("Waiting for permission"));
                assert_eq!(parsed.progress, Some(40));
                assert_eq!(parsed.id.as_deref(), Some("tsession/tchild"));
            }
            other => panic!("expected a parsed report, got {other:?}"),
        }

        let wire = encode_clear("tsession/tchild").expect("clear must encode");
        let events = screen.process(wire.as_bytes());
        assert_eq!(events.len(), 1, "clear must surface exactly once: {events:?}");
        match &events[0] {
            RioEvent::ProgramStatus(ProgramStatusEvent::Report(parsed)) => {
                assert_eq!(parsed.state, ProgramState::Clear);
                assert_eq!(parsed.id.as_deref(), Some("tsession/tchild"));
            }
            other => panic!("expected a parsed clear, got {other:?}"),
        }
    }

    #[test]
    fn terminal_without_opt_in_stays_silent_on_program_status_bytes() {
        // Monitors and any future non-interactive screen construct the grid
        // without the opt-in: queries go unanswered and reports never surface,
        // so programs cannot believe in a protocol nobody acts on.
        let mut screen = TerminalScreen::new(80, 24, 10);
        assert!(screen.process(b"\x1b]7501;?\x07").is_empty());
        assert!(screen.process(b"\x1b]7501;state=working:app=demo\x07").is_empty());
        // A full reset still emits its own grid events, but never status ones.
        let events = screen.process(b"\x1b]133;A\x07\x1bc");
        assert!(
            events
                .iter()
                .all(|event| !matches!(event, RioEvent::ProgramStatus(_) | RioEvent::PtyWrite(..))),
            "unopted screens must not speak 7501: {events:?}"
        );
    }

    #[test]
    fn terminal_tab_drain_feeds_program_status_into_the_header_summary() {
        let dir = tempfile::tempdir().unwrap();
        let size = PtySize { rows: 4, cols: 80, pixel_width: 0, pixel_height: 0 };
        let mut tab =
            TerminalTab::spawn(dir.path(), Path::new("/bin/sh"), size, List::from(&Colors::default())).unwrap();
        assert_eq!(tab.program_status_summary(), None);
        tab.input(b"printf '\\033]7501;state=working:app=demo:msg=V29ya2luZw==\\007'\n".to_vec())
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let _drained = tab.drain();
            if tab.program_status_summary().is_some() {
                break;
            }
            assert!(Instant::now() < deadline, "live report never reached the store");
            std::thread::sleep(Duration::from_millis(10));
        }
        let summary = tab.program_status_summary().expect("report must be stored");
        assert_eq!(summary.state, rio_vt::event::ProgramState::Working);
        assert_eq!(summary.detail, "Working");
        // A root clear retires the record; the header goes quiet again.
        tab.input(b"printf '\\033]7501;state=clear\\007'\n".to_vec()).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let _drained = tab.drain();
            if tab.program_status_summary().is_none() {
                break;
            }
            assert!(Instant::now() < deadline, "clear never retired the record");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn terminal_monitor_drops_program_status_bytes_without_records() {
        let size = PtySize { rows: 4, cols: 80, pixel_width: 0, pixel_height: 0 };
        let mut tab = TerminalTab::monitor(size, List::from(&Colors::default()));
        let drain = tab.feed_output("\x1b]7501;state=working:app=demo:msg=V29ya2luZw==\x07done");
        assert!(
            !drain.events.iter().any(|event| matches!(event, RioEvent::ProgramStatus(_))),
            "monitors never surface status events: {:?}",
            drain.events
        );
        assert_eq!(tab.program_status_summary(), None);
        let rendered = tab
            .display_rows()
            .iter()
            .map(|row| row.iter().map(|run| run.text.as_str()).collect::<String>())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(rendered.contains("done"), "surrounding text survives: {rendered:?}");
        assert!(!rendered.contains("7501"), "no escape residue leaks: {rendered:?}");
    }

    #[test]
    fn terminal_tab_drain_retires_transient_records_on_prompt_and_exit() {
        let dir = tempfile::tempdir().unwrap();
        let size = PtySize { rows: 4, cols: 80, pixel_width: 0, pixel_height: 0 };
        let mut tab =
            TerminalTab::spawn(dir.path(), Path::new("/bin/sh"), size, List::from(&Colors::default())).unwrap();
        fn drain_until(tab: &mut TerminalTab, what: &str, mut done: impl FnMut(&TerminalTab) -> bool) {
            let deadline = Instant::now() + Duration::from_secs(5);
            loop {
                let _drained = tab.drain();
                if done(tab) {
                    break;
                }
                assert!(Instant::now() < deadline, "{what} never landed");
                std::thread::sleep(Duration::from_millis(10));
            }
        }

        // A working record lands, then a shell prompt retires it.
        tab.input(b"printf '\\033]7501;state=working:msg=V29ya2luZw==\\007'\n".to_vec())
            .unwrap();
        drain_until(&mut tab, "working record", |tab| tab.program_status_summary().is_some());
        tab.input(b"printf '\\033]133;A\\007'\n".to_vec()).unwrap();
        drain_until(&mut tab, "prompt retirement", |tab| tab.program_status_summary().is_none());

        // Exit drops the transient child but keeps the settled root outcome.
        tab.input(b"printf '\\033]7501;state=working:id=job:msg=V29ya2luZw==\\007'\n".to_vec())
            .unwrap();
        drain_until(&mut tab, "child record", |tab| {
            tab.program_status_summary().is_some_and(|summary| summary.detail == "Working")
        });
        tab.input(b"printf '\\033]7501;state=done:msg=RG9uZQ==\\007'\n".to_vec())
            .unwrap();
        drain_until(&mut tab, "done record", |tab| {
            tab.program_status_summary()
                .is_some_and(|summary| summary.state == rio_vt::event::ProgramState::Working)
        });
        tab.input(b"exit 0\n".to_vec()).unwrap();
        drain_until(&mut tab, "shell exit", |tab| {
            tab.exit_status.is_some()
                && tab.program_status_summary().is_some_and(|summary| {
                    summary.state == rio_vt::event::ProgramState::Done && summary.detail == "Done"
                })
        });
        let summary = tab.program_status_summary().expect("done must survive the exit");
        assert_eq!(summary.state, rio_vt::event::ProgramState::Done);
        assert_eq!(summary.detail, "Done");
    }

    #[test]
    fn terminal_tab_drain_caps_view_events_under_bell_flood() {
        let dir = tempfile::tempdir().unwrap();
        let size = PtySize { rows: 4, cols: 40, pixel_width: 0, pixel_height: 0 };
        let mut tab =
            TerminalTab::spawn(dir.path(), Path::new("/bin/sh"), size, List::from(&Colors::default())).unwrap();
        // 16KB of BELs: Rio emits one event per bell with no coalescing,
        // so at least one drain batch overflows the cap 64x over.
        tab.input(b"awk 'BEGIN{for(i=0;i<16384;i++)printf \"\\a\"}'; exit 0\n".to_vec())
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut max_events = 0;
        let mut bells_seen = 0;
        // Wait on the property itself, not a grid marker: any marker we type
        // also appears in the input echo, which broke the wait under load.
        loop {
            assert!(Instant::now() < deadline, "bell flood did not overflow the cap");
            let drain = tab.drain();
            max_events = max_events.max(drain.events.len());
            bells_seen += drain.events.iter().filter(|event| matches!(event, RioEvent::Bell(_))).count();
            if max_events == MAX_VIEW_EVENTS_PER_DRAIN && bells_seen > 0 {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(max_events, MAX_VIEW_EVENTS_PER_DRAIN, "no batch hit the cap: the flood never overflowed it");
        // Drain to stream end so teardown settles before the tab drops.
        let deadline = Instant::now() + Duration::from_secs(5);
        while !tab.output_closed {
            assert!(Instant::now() < deadline, "stream did not close after the flood");
            let _drained = tab.drain();
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn terminal_palette_tracks_theme_without_replacing_ansi_colors() {
        let mut colors = ThemeColor::default();
        colors.foreground = gpui_kit::rgb(0xf0e0d0).into();
        colors.background = gpui_kit::rgb(0x102030).into();
        colors.caret = gpui_kit::rgb(0x80a0c0).into();
        let palette = palette_for_theme(&colors, true);
        let expected = |color: Hsla| {
            let color: Rgba = color.into();
            [color.r, color.g, color.b, color.a]
        };
        assert_eq!(palette[NamedColor::Foreground], expected(colors.foreground));
        assert_eq!(palette[NamedColor::Background], expected(colors.background));
        assert_eq!(palette[NamedColor::Cursor], expected(colors.caret));
        assert_eq!(palette[NamedColor::Red], List::from(&Colors::default())[NamedColor::Red]);
    }

    #[test]
    fn terminal_palette_dark_table_keeps_rio_defaults() {
        let colors = ThemeColor::default();
        let palette = palette_for_theme(&colors, true);
        let rio = List::from(&Colors::default());
        for slot in 0..16 {
            assert_eq!(palette[slot], rio[slot], "dark slot {slot} must stay Rio's default");
        }
    }

    #[test]
    fn terminal_palette_light_table_holds_contrast_on_every_light_theme() {
        use super::super::themes::{all_themes, contrast_ratio};
        let lights: Vec<_> = all_themes()
            .iter()
            .filter(|theme| theme.mode == gpui_kit::component::theme::ThemeMode::Light)
            .collect();
        assert!(!lights.is_empty(), "expected at least one built-in light theme");
        let colors = ThemeColor::default();
        let palette = palette_for_theme(&colors, false);
        let rio = List::from(&Colors::default());
        for slot in 0..16 {
            assert_ne!(palette[slot], rio[slot], "light slot {slot} must differ from dark");
            let [r, g, b, _] = palette[slot];
            let fg = Hsla::from(Rgba { r, g, b, a: 1.0 });
            for theme in &lights {
                let ratio = contrast_ratio(fg, theme.background);
                assert!(ratio >= 4.5, "{} slot {slot} fails AA: {ratio}", theme.id);
            }
        }
        // Theme chrome still wins for the default cells in both modes.
        let dark = palette_for_theme(&colors, true);
        assert_eq!(palette[NamedColor::Foreground], dark[NamedColor::Foreground]);
        assert_eq!(palette[NamedColor::Background], dark[NamedColor::Background]);
    }

    #[test]
    fn terminal_palette_ciapre_table_holds_contrast_on_ciapre_theme() {
        // Named-pairing proof, deliberately narrower than the light table's
        // every-theme sweep: a fixed muted scheme cannot hold 4.5 on
        // mid-dark grounds (zenburn #3F3F3F drags alert red to 4.0), and
        // chasing that would neon-ize the red past its own bright slot.
        // Rio's own dark table promises less (its black fails AA on every
        // dark ground), so the scheme promises AA on Ciapre, where darker
        // grounds only read better by monotonicity.
        use super::super::themes::{ThemeId, contrast_ratio, find};
        let ciapre = find(ThemeId::ciapre::BASE).expect("ciapre is a built-in theme");
        let colors = ThemeColor::default();
        let palette = ciapre_palette(&colors);
        let rio = List::from(&Colors::default());
        for slot in 0..16 {
            assert_ne!(palette[slot], rio[slot], "ciapre slot {slot} must differ from Rio dark");
            let [r, g, b, _] = palette[slot];
            let fg = Hsla::from(Rgba { r, g, b, a: 1.0 });
            let ratio = contrast_ratio(fg, ciapre.background);
            assert!(ratio >= 4.5, "ciapre slot {slot} fails AA: {ratio}");
        }
    }

    #[test]
    fn terminal_palette_ciapre_tracks_chrome_keeps_hue_true_slots() {
        let mut colors = ThemeColor::default();
        colors.foreground = gpui_kit::rgb(0xf0e0d0).into();
        colors.background = gpui_kit::rgb(0x102030).into();
        colors.caret = gpui_kit::rgb(0x80a0c0).into();
        let palette = ciapre_palette(&colors);
        let expected = |color: Hsla| {
            let color: Rgba = color.into();
            [color.r, color.g, color.b, color.a]
        };
        assert_eq!(palette[NamedColor::Foreground], expected(colors.foreground));
        assert_eq!(palette[NamedColor::Background], expected(colors.background));
        assert_eq!(palette[NamedColor::Cursor], expected(colors.caret));
        // The scheme slots ignore the active theme and stay hue-true: red
        // pins the authored alert-family hex, the rest prove dominance.
        let red = rio_vt::config::colors::ColorBuilder::from_hex(
            "#C16A68".to_owned(),
            rio_vt::config::colors::Format::SRGB0_1,
        )
        .map(|built| built.to_arr())
        .unwrap();
        assert_eq!(palette[NamedColor::Red], red);
        let [r, g, b, _] = palette[NamedColor::Red];
        assert!(r > g && r > b, "ciapre red must read red");
        let [r, g, b, _] = palette[NamedColor::Green];
        assert!(g > r && g > b, "ciapre green must read green");
        let [r, g, b, _] = palette[NamedColor::Yellow];
        assert!(r > b && g > b, "ciapre yellow must read yellow");
        let [r, g, b, _] = palette[NamedColor::Blue];
        assert!(b > r && b > g, "ciapre blue must read blue");
        let [r, g, b, _] = palette[NamedColor::Magenta];
        assert!(r > g && b > g, "ciapre magenta must read magenta");
        let [r, g, b, _] = palette[NamedColor::Cyan];
        assert!(g > r && b > r, "ciapre cyan must read cyan");
    }

    #[test]
    fn terminal_palette_latte_table_holds_contrast_on_latte_theme() {
        // Named-pairing proof like the Ciapre table: the fixed scheme
        // promises AA on its own latte ground, where darker grounds only
        // read better by monotonicity. The shared light table stays the
        // universal every-light option.
        use super::super::themes::{ThemeId, contrast_ratio, find};
        let latte = find(ThemeId::catppuccin::LATTE).expect("latte is the default light theme");
        let colors = ThemeColor::default();
        let palette = latte_palette(&colors);
        let rio = List::from(&Colors::default());
        for slot in 0..16 {
            assert_ne!(palette[slot], rio[slot], "latte slot {slot} must differ from Rio dark");
            let [r, g, b, _] = palette[slot];
            let fg = Hsla::from(Rgba { r, g, b, a: 1.0 });
            let ratio = contrast_ratio(fg, latte.background);
            assert!(ratio >= 4.5, "latte slot {slot} fails AA: {ratio}");
        }
    }

    #[test]
    fn terminal_palette_latte_tracks_chrome_keeps_hue_true_slots() {
        let mut colors = ThemeColor::default();
        colors.foreground = gpui_kit::rgb(0x202020).into();
        colors.background = gpui_kit::rgb(0xf0ece2).into();
        colors.caret = gpui_kit::rgb(0x406060).into();
        let palette = latte_palette(&colors);
        let expected = |color: Hsla| {
            let color: Rgba = color.into();
            [color.r, color.g, color.b, color.a]
        };
        assert_eq!(palette[NamedColor::Foreground], expected(colors.foreground));
        assert_eq!(palette[NamedColor::Background], expected(colors.background));
        assert_eq!(palette[NamedColor::Cursor], expected(colors.caret));
        // The scheme slots ignore the active theme and stay hue-true: red
        // pins the authored pink hex, the rest prove dominance.
        let red = rio_vt::config::colors::ColorBuilder::from_hex(
            "#C20E33".to_owned(),
            rio_vt::config::colors::Format::SRGB0_1,
        )
        .map(|built| built.to_arr())
        .unwrap();
        assert_eq!(palette[NamedColor::Red], red);
        let [r, g, b, _] = palette[NamedColor::Red];
        assert!(r > g && r > b, "latte red must read red");
        let [r, g, b, _] = palette[NamedColor::Green];
        assert!(g > r && g > b, "latte green must read green");
        let [r, g, b, _] = palette[NamedColor::Yellow];
        assert!(r > b && g > b, "latte yellow must read yellow");
        let [r, g, b, _] = palette[NamedColor::Blue];
        assert!(b > r && b > g, "latte blue must read blue");
        let [r, g, b, _] = palette[NamedColor::Magenta];
        assert!(r > g && b > g, "latte magenta must read magenta");
        let [r, g, b, _] = palette[NamedColor::Cyan];
        assert!(g > r && b > r, "latte cyan must read cyan");
    }

    #[test]
    fn terminal_tab_color_query_uses_palette_and_session_override() {
        let mut screen = TerminalScreen::new(8, 2, 10);
        let mut palette = List::from(&Colors::default());
        palette[1] = [0.0, 1.0, 0.0, 1.0];
        let size = PtySize::default();
        let events = screen.process(b"\x1b]4;1;?\x07");
        let response = events
            .into_iter()
            .find_map(|event| terminal_reply(&event, size, &screen, &palette))
            .unwrap();
        assert!(response.contains("rgb:0000/ffff/0000"));
        let _events = screen.process(b"\x1b]4;1;rgb:ff/00/00\x07");
        let events = screen.process(b"\x1b]4;1;?\x07");
        let response = events
            .into_iter()
            .find_map(|event| terminal_reply(&event, size, &screen, &palette))
            .unwrap();
        assert!(response.contains("rgb:ffff/0000/0000"));
    }

    #[test]
    fn terminal_tab_answers_pixel_size_queries_with_current_dimensions() {
        let mut screen = TerminalScreen::new(50, 5, 10);
        let first = PtySize {
            rows: 5,
            cols: 50,
            pixel_width: 640,
            pixel_height: 180,
        };
        let second = PtySize {
            rows: 9,
            cols: 70,
            pixel_width: 910,
            pixel_height: 270,
        };
        let replies = |events: Vec<RioEvent>, size| {
            events
                .into_iter()
                .filter_map(|event| {
                    terminal_reply(&event, size, &TerminalScreen::new(1, 1, 0), &List::from(&Colors::default()))
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(replies(screen.process(b"\x1b[14t"), first), ["\x1b[4;180;640t"]);
        let _events = screen.resize(second.cols, second.rows);
        assert_eq!(replies(screen.process(b"\x1b[14t"), second), ["\x1b[4;270;910t"]);
    }

    #[test]
    fn terminal_tab_drains_output_until_stream_closes_after_exit() {
        let dir = tempfile::tempdir().unwrap();
        let size = PtySize { rows: 4, cols: 40, pixel_width: 0, pixel_height: 0 };
        let mut tab =
            TerminalTab::spawn(dir.path(), Path::new("/bin/sh"), size, List::from(&Colors::default())).unwrap();
        tab.resize(PtySize { rows: 5, cols: 50, ..size }).unwrap();
        assert_eq!(tab.screen.grid().display_iter().count(), 250);
        tab.input(b"printf '\\007TAB_''MARKER'; exit 7\n".to_vec()).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut bell_seen = false;
        let mut changed = false;
        while tab.exit_status.is_none() || !tab.output_closed {
            assert!(Instant::now() < deadline, "terminal did not finish");
            let drain = tab.drain();
            changed |= drain.changed;
            bell_seen |= drain.events.iter().any(|event| matches!(event, RioEvent::Bell(_)));
            std::thread::sleep(Duration::from_millis(10));
        }
        let text: String = tab.screen.grid().display_iter().map(|cell| cell.square.c()).collect();
        assert!(text.contains("TAB_MARKER"));
        assert!(bell_seen);
        assert!(changed);
        assert!(!tab.drain().changed);
        assert!(tab.exit_status.as_deref().unwrap().contains('7'));
        assert!(tab.error.is_none(), "{:?}", tab.error);
    }

    #[test]
    fn terminal_tab_tracks_application_cursor_mode() {
        let dir = tempfile::tempdir().unwrap();
        let size = PtySize { rows: 4, cols: 40, pixel_width: 0, pixel_height: 0 };
        let mut tab =
            TerminalTab::spawn(dir.path(), Path::new("/bin/sh"), size, List::from(&Colors::default())).unwrap();
        assert!(!tab.app_cursor());
        let _events = tab.screen.process(b"\x1b[?1h");
        assert!(tab.app_cursor());
        let _events = tab.screen.process(b"\x1b[?1l");
        assert!(!tab.app_cursor());
    }
