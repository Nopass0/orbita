//! Exercise the same checked-in programs through both production tab paths.
//! The V8 variant uses a developer-supplied local worker in the host suite.
use super::*;

fn check(program: &str) {
    check_body("<p>Probe</p>", program);
}

fn check_body(body: &str, program: &str) {
    let _slot = JS_SLOT.lock().unwrap_or_else(|e| e.into_inner());
    let mut system = Broker::default();
    let mut ui = Ui::new();
    let html = alloc::format!("<body>{body}<script>document.title={program};</script></body>");
    let mut tab = start(&html);
    frame(&mut tab, &mut system, &mut ui, 960, None, false);
    drain(&mut tab, &mut system);
    frame(&mut tab, &mut system, &mut ui, 960, None, false);
    assert_eq!(tab.session.fault, None);
    assert_eq!(tab.session.errors, 0);
    assert_eq!(tab.document.title, "ok");
    assert!(system.requests.is_empty());
}

#[test]
fn script_listeners_survive_replacement_and_honor_abort_during_dispatch() {
    check(include_str!("../script/tests/script_listeners.js"));
}

#[test]
fn plugin_lists_match_the_available_browser_features() {
    check(
        r#"(() => {
            const {plugins, mimeTypes} = navigator;
            if (navigator.pdfViewerEnabled !== false || plugins !== navigator.plugins ||
                mimeTypes !== navigator.mimeTypes) return "identity changed";
            plugins.refresh();
            return plugins instanceof PluginArray && mimeTypes instanceof MimeTypeArray &&
                plugins.length === 0 && mimeTypes.length === 0 &&
                plugins.item(0) === null && mimeTypes.namedItem('application/pdf') === null &&
                [...plugins, ...mimeTypes].length === 0 ? "ok" : "bad registration";
        })()"#,
    );
}

#[test]
fn top_level_window_is_local_to_one_document() {
    check(include_str!("../script/tests/window_context.js"));
    check(
        r#"window.name === "" && window.frames === window && window.length === 0 &&
        window.frameElement === null && document.referrer === "" ? "ok" : "leaked context""#,
    );
}

#[test]
fn ancestor_origins_is_a_stable_empty_dom_string_list() {
    check(include_str!("../script/tests/ancestor_origins.js"));
}

#[test]
fn parsed_and_created_scripts_share_the_html_namespace() {
    check(
        r#"(() => {
            const parsed = document.currentScript;
            const created = document.createElement("script");
            return parsed instanceof HTMLScriptElement && parsed === document.scripts[0] &&
                parsed.namespaceURI === "http://www.w3.org/1999/xhtml" &&
                parsed.namespaceURI === created.namespaceURI ? "ok" : "wrong namespace";
        })()"#,
    );
}

#[test]
fn deferred_scripts_see_interactive_before_dom_content_loaded() {
    let _slot = JS_SLOT.lock().unwrap_or_else(|e| e.into_inner());
    let mut system = Broker::default();
    let mut tab = start(
        r#"<script defer src=/answer></script>
        <script defer src=/scripts/classic.js></script>
        <script type=module>window.step("module","interactive");</script>
        <script defer>
          const events=[], scripts=document.scripts;
          window.step=(label,state,current=null)=>{
            if(document.currentScript!==current || document.readyState!==state) throw Error(label);
            events.push(label);
          };
          step("boot","loading",scripts[3]);
          window.onClassic=el=>{
            if(el===scripts[4]) step("async","loading",scripts[4]);
            else {
              step("defer","interactive",scripts[1]);
              Promise.resolve().then(()=>step("job","interactive"));
            }
          };
          scripts[0].addEventListener("error",()=>step("error","interactive"));
          scripts[1].addEventListener("load",()=>step("loaded","interactive"));
          document.addEventListener("readystatechange",()=>step(document.readyState,document.readyState));
          document.addEventListener("DOMContentLoaded",()=>step("dom","interactive"));
          window.addEventListener("load",()=>{
            step("load","complete");
            document.title=events.join(" ");
          });
        </script>
        <script async defer src=/scripts/classic.js></script>
        <script>step("last","loading",scripts[5]);</script>"#,
    );
    drain(&mut tab, &mut system);
    assert_eq!(tab.session.fault, None);
    assert_eq!(tab.session.errors, 0);
    assert_eq!(tab.resources.failures, 1); // /answer is text/plain
    assert_eq!(
        tab.document.title,
        "boot async last interactive error defer job loaded module dom complete load"
    );
}

#[test]
fn html_document_factory_isolates_nodes_and_resources() {
    check(include_str!("../script/tests/implementation.js"));
}

#[test]
fn attributes_keep_live_nodes_across_mutation_and_adoption() {
    let body = r#"<p data-test="start" class="stored">Probe</p>"#;
    let program = include_str!("../script/tests/attribute_nodes.js");
    check_body(body, program);
    check_body(&alloc::format!("{body}{}", "<br>".repeat(128)), program);
    check(include_str!("../script/tests/attribute_namespaces.js"));
}

#[test]
fn character_data_uses_utf16_and_notifies_observers() {
    check(include_str!("../script/tests/character_data.js"));
}

#[test]
fn wheel_events_keep_mouse_coordinates_and_finite_deltas() {
    check(include_str!("../script/tests/wheel_events.js"));
}

#[test]
fn css_events_are_typed_read_only_and_untrusted() {
    check(include_str!("../script/tests/css_events.js"));
}

#[test]
fn legacy_event_factories_require_correct_initialization() {
    check(include_str!("../script/tests/legacy_events.js"));
}

#[test]
fn retained_canvas_paths_copy_transform_and_fill() {
    check(include_str!("../script/tests/path2d.js"));
}

#[test]
fn hit_rows_keep_borders_vertices_and_implicit_closing_edges() {
    check(r#"(()=>{
        const c=document.createElement("canvas"), ctx=c.getContext("2d");
        const p=new Path2D("M0 2h8v3H0 M2 20h4v4H2");
        for(const rule of ["nonzero","evenodd"]) {
            for(const [x,y] of [[0,2],[8,5],[3,2],[4,5],[0,4],[4,20],[2,23],[6,22]])
                if(!ctx.isPointInPath(p,x,y,rule)) throw Error("missing border");
            for(const [x,y] of [[-1,2],[9,5],[4,5.1],[4,19.9],[2,25],[1,22]])
                if(ctx.isPointInPath(p,x,y,rule)) throw Error("outside");
        }
        const copy=new Path2D(p);
        copy.lineTo(0,21); copy.moveTo(3,3); copy.lineTo(1,2);
        if(!ctx.isPointInPath(copy,0,21) || ctx.isPointInPath(p,0,21)) throw Error("copy");
        return "ok";
    })()"#);
}

#[test]
fn retained_path_limits_are_atomic() {
    check(include_str!("../script/tests/path2d_quota.js"));
}

#[test]
fn window_interfaces_enforce_identity_and_document_url_authority() {
    check(include_str!("../script/tests/window_interfaces.js"));
}

#[test]
fn window_interfaces_survive_tab_traversal_and_resize() {
    let _slot = JS_SLOT.lock().unwrap();
    let mut system = Broker::default();
    let mut ui = Ui::new();
    let mut tab = start(
        r##"<body><script>
        const display=screen, initial=display.width, address=location, entries=history, visited=[];
        let resized=false;
        function report() {
            if(display!==screen || address!==location || entries!==history ||
                display.width!==innerWidth || display.height!==innerHeight) throw Error("identity");
            document.title=visited.join("/")+ (resized?" resized":"");
        }
        Window.prototype.addEventListener.call(window,"resize",()=>{
            if(display.width<initial) resized=true;
            report();
        });
        addEventListener("popstate",event=>{
            if(event.state!==entries.state || address.hash!==(event.state.page===1?"":"#detail"))
                throw Error("state");
            visited.push(event.state.page);
            report();
            if(visited.length===1) History.prototype.forward.call(entries);
        });
        History.prototype.replaceState.call(entries,{page:1},"","/cards/one");
        History.prototype.pushState.call(entries,{page:2},"","two#detail");
        History.prototype.back.call(entries);
        </script></body>"##,
    );
    for (width, title) in [(960, "1/2"), (390, "1/2 resized")] {
        for _ in 0..2 {
            frame(&mut tab, &mut system, &mut ui, width, None, false);
            drain(&mut tab, &mut system);
        }
        assert_eq!(tab.session.fault, None);
        assert_eq!(tab.session.errors, 0);
        assert_eq!(tab.document.title, title);
        assert_eq!(tab.url(), "https://example.test/cards/two#detail");
        assert_eq!(tab.history.len(), 2);
        assert!(system.requests.is_empty());
    }
}

#[test]
fn form_controls_share_prototypes_across_parsing_cloning_and_creation() {
    check_body(
        "<input><textarea></textarea><button></button><select><option>A</option></select><details></details>",
        include_str!("../script/tests/form_prototypes.js"),
    );
}

#[test]
fn document_sections_and_containers_expose_distinct_html_interfaces() {
    let body = concat!(
        "<div></div><span></span><p></p>",
        "<h1></h1><h2></h2><h3></h3><h4></h4><h5></h5><h6></h6>"
    );
    let program = include_str!("../script/tests/container_interfaces.js");
    // Each case clones elements in five namespaces. Keep all assertions
    // within the regular per-script fuel budget of the optional engine.
    // The native worker also exercises every interface in the same realm.
    let groups: &[&str] = if cfg!(feature = "quickjs") {
        &["'containers'", "'headings'", "'metadata'", "'properties'"]
    } else {
        &[""]
    };
    let packed = alloc::format!("{body}{}", "<br>".repeat(128));
    for group in groups {
        let script = alloc::format!("{program}({group})");
        check_body(body, &script);
        check_body(&packed, &script);
    }
}

#[test]
fn picture_and_source_reflect_live_image_and_media_candidates() {
    let body = "<picture><source type='image/webp' sizes='50vw'></picture><video><source></video>";
    let program = include_str!("../script/tests/source_interfaces.js");
    check_body(body, program);
    check_body(&alloc::format!("{body}{}", "<br>".repeat(128)), program);
}

#[test]
fn custom_element_registration_tracks_initial_and_changed_shadow_trees() {
    let body = concat!(
        "<test-item id='a'><test-item id='b'></test-item></test-item><test-item id='c'></test-item>",
        "<test-child id='old'></test-child><div id='outer'><test-child id='light'></test-child></div>",
        "<test-outer></test-outer><test-inner id='inner'></test-inner>",
    );
    let packed = alloc::format!("{body}{}", "<br>".repeat(128));
    let code = include_str!("../script/tests/custom_registry.js");
    for group in ["names", "changes", "nested", "getters", "library"] {
        let program = alloc::format!("{code}('{group}')");
        check_body(body, &program);
        check_body(&packed, &program);
    }
}

#[test]
fn unknown_html_param_and_custom_elements_have_distinct_prototypes() {
    let body = "<orbunknown></orbunknown><param name='v' value='42'><orb-later></orb-later>";
    let program = include_str!("../script/tests/unknown_interfaces.js");
    let packed = alloc::format!("{body}{}", "<br>".repeat(128));
    let groups: &[&str] = if cfg!(feature = "quickjs") {
        &["'unknown'", "'param'", "'custom'"]
    } else {
        &[""]
    };
    for group in groups {
        let script = alloc::format!("{program}({group})");
        check_body(body, &script);
        check_body(&packed, &script);
    }
}

#[test]
fn text_markup_interfaces_follow_live_attributes_and_the_correct_prototype() {
    let body = concat!(
        "<br><hr><data></data><time></time><dl></dl>",
        "<ins></ins><del></del><q></q><blockquote></blockquote>",
    );
    let packed = alloc::format!("{body}{}", "<br>".repeat(128));
    let program = include_str!("../script/tests/text_interfaces.js");
    let groups: &[&str] = if cfg!(feature = "quickjs") {
        &["'separators'", "'values'", "'edits'", "'quotes'"]
    } else {
        &[""]
    };
    for group in groups {
        let script = alloc::format!("{program}({group})");
        check_body(body, &script);
        check_body(&packed, &script);
    }
}

#[test]
fn list_interfaces_keep_live_collections_and_associated_controls() {
    let body = concat!(
        "<ul><li></li></ul><ol></ol><menu></menu><pre></pre><dir></dir>",
        "<map></map><datalist></datalist><label></label>",
        "<fieldset><legend></legend></fieldset><select><optgroup></optgroup></select>",
    );
    let packed = alloc::format!("{body}{}", "<br>".repeat(128));
    let program = include_str!("../script/tests/list_interfaces.js");
    let groups: &[&str] = if cfg!(feature = "quickjs") {
        &["'lists'", "'pre'", "'collections'", "'controls'"]
    } else {
        &[""]
    };
    for group in groups {
        let script = alloc::format!("{program}({group})");
        check_body(body, &script);
        check_body(&packed, &script);
    }
}

#[test]
fn html_table_rows_and_cells_follow_mutations_and_exclude_nested_tables() {
    let body = concat!(
        "<table><caption></caption><colgroup><col></colgroup>",
        "<thead><tr><th></th></tr></thead>",
        "<tbody><tr><td></td></tr></tbody><tfoot></tfoot></table>",
    );
    let packed = alloc::format!("{body}{}", "<br>".repeat(128));
    let program = include_str!("../script/tests/table_interfaces.js");
    let groups: &[&str] = if cfg!(feature = "quickjs") {
        &[
            "'first'",
            "'second'",
            "'third'",
            "'structure'",
            "'rows'",
            "'cells'",
        ]
    } else {
        &[""]
    };
    for group in groups {
        let script = alloc::format!("{program}({group})");
        check_body(body, &script);
        check_body(&packed, &script);
    }
}

#[test]
fn parent_node_is_a_read_only_live_link_across_moves_and_snapshots() {
    let body = "<section><article><em></em></article></section>";
    let program = include_str!("../script/tests/parent_node.js");
    check_body(body, program);
    check_body(&alloc::format!("{body}{}", "<br>".repeat(128)), program);
}

#[test]
fn meter_and_progress_have_real_numeric_ranges_and_live_label_associations() {
    let body = "<progress max=4 value=1></progress><meter min=-2 max=6></meter>";
    let program = include_str!("../script/tests/indicator_interfaces.js");
    let packed = alloc::format!("{body}{}", "<br>".repeat(128));
    let groups: &[&str] = if cfg!(feature = "quickjs") {
        &["'types'", "'progress'", "'meter'", "'labels'"]
    } else {
        &[""]
    };
    for group in groups {
        let script = alloc::format!("{program}({group})");
        check_body(body, &script);
        check_body(&packed, &script);
    }
}
