use super::*;

#[cfg(all(target_os = "linux", feature = "web-request-profile", not(feature = "quickjs")))]
#[test]
#[ignore = "requires a trusted local V8 pipe with LATEKINDS01"]
fn late_exception_codes_reach_the_real_browser_without_publishing_page_text() {
    let _guard = JS_SLOT.lock().unwrap_or_else(|e| e.into_inner());
    let mut tab = start(
        r#"<script>
            const s=document.createElement('script');
            s.textContent='void (void 0).appendChild';
            document.head.appendChild(s);
        </script>"#,
    );
    let mut sys = Broker::default();
    drain(&mut tab, &mut sys);
    assert_eq!(tab.session.fault, None);
    assert_eq!(tab.session.initial_exception_kinds(), Some([0; 7]));
    let row = tab.session.late_exception_counts().expect("late V8 profile");
    assert_ne!(row[0], 0);
    assert_eq!(&row[1..], &[0, 1, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0x1314c, 0, 1, 0, 0]);
    assert!(sys.requests.is_empty());
}

#[cfg(all(target_os = "linux", feature = "web-request-profile", not(feature = "quickjs")))]
#[test]
#[ignore = "requires a trusted local V8 pipe with LATETHROW01"]
fn late_thrown_dom_error_is_classified_without_copying_page_data() {
    let _guard = JS_SLOT.lock().unwrap_or_else(|e| e.into_inner());
    let mut tab = start(
        r#"<script>
            const s=document.createElement('script');
            s.textContent='throw new DOMException("local-only", "InvalidStateError")';
            document.head.appendChild(s);
        </script>"#,
    );
    let mut sys = Broker::default();
    drain(&mut tab, &mut sys);
    assert_eq!(tab.session.fault, None);
    assert_eq!(tab.session.initial_exception_kinds(), Some([0; 7]));
    let row = tab.session.late_exception_counts().expect("late V8 profile");
    assert_ne!(row[0], 0);
    assert_eq!(&row[1..], &[0, 1, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0x10010, 1]);
    assert!(sys.requests.is_empty());
}

#[cfg(all(target_os = "linux", feature = "web-request-profile", not(feature = "quickjs")))]
#[test]
#[ignore = "requires a trusted local V8 pipe with LATETHROW02"]
fn late_history_limit_uses_a_fixed_category_for_a_real_rejection() {
    let _guard = JS_SLOT.lock().unwrap_or_else(|e| e.into_inner());
    let mut tab = start(
        r##"<script>
            const s=document.createElement('script');
            s.textContent='history.pushState(null,"","#"+"雪".repeat(700))';
            document.head.appendChild(s);
        </script>"##,
    );
    let mut sys = Broker::default();
    drain(&mut tab, &mut sys);
    assert_eq!(tab.session.fault, None);
    assert_eq!(tab.session.initial_exception_kinds(), Some([0; 7]));
    let row = tab.session.late_exception_counts().expect("late V8 profile");
    assert_ne!(row[0], 0);
    assert_eq!(&row[1..], &[0, 1, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0x10020, 1]);
    assert!(sys.requests.is_empty());
}

#[test]
fn webpack_lazy_route_uses_real_public_path_chunk_cache_and_history() {
    let _guard = JS_SLOT.lock().unwrap_or_else(|e| e.into_inner());
    for width in [390, 1024] {
        let mut sys = Broker::default();
        let mut ui = Ui::new();
        ui.touch = width == 390;
        ui.look.animations = false;
        let mut t = start(include_str!(
            "../../../../../../scripts/fixtures/web/routes-lazy.html"
        ));
        frame(&mut t, &mut sys, &mut ui, width, None, false);
        drain(&mut t, &mut sys);
        assert_eq!(
            sys.requests,
            [
                "https://example.test/assets/entry.js",
                "https://example.test/online"
            ],
            "{:?} {}",
            t.session.fault,
            t.session.errors
        );
        frame(&mut t, &mut sys, &mut ui, width, None, false);
        let point = button(&t, &ui, "show").center();
        click(&mut t, &mut sys, &mut ui, width, point);
        drain(&mut t, &mut sys);
        assert_eq!(
            &sys.requests[2..],
            [
                "https://example.test/assets/ridge.js",
                "https://example.test/arrived"
            ],
            "{:?} {}",
            t.session.fault,
            t.session.errors
        );
        assert_eq!(t.document.title, "Cedar ridge");
        assert_eq!(t.url(), "https://example.test/routes/ridge");
        frame(&mut t, &mut sys, &mut ui, width, None, false);
        let point = button(&t, &ui, "show").center();
        click(&mut t, &mut sys, &mut ui, width, point);
        drain(&mut t, &mut sys);
        assert_eq!(&sys.requests[4..], ["https://example.test/pinned"]);
        assert_eq!(t.session.errors, 0);
    }
}

#[test]
fn late_classic_script_is_current_only_during_execution_and_runs_at_most_once() {
    let _guard = JS_SLOT.lock().unwrap_or_else(|e| e.into_inner());
    let mut sys = Broker::default();
    let mut t = start(
        r#"
      <script>
        const current=document.currentScript;
        let events=[];
        window.onClassic=el=>{
          if(el===script)events.push(el.src.split('/').pop());
          Promise.resolve().then(()=>events.push(document.currentScript===null?'job':'stale'));
        }
        const script=document.createElement('script');
        script.async=false;
        script.src='./scripts/classic.js';
        script.onload=()=>{
           if(document.currentScript===null)events.push('load');
           document.title=events.join(' ');
           script.remove();
           document.head.appendChild(script);
        };
        document.head.appendChild(script);
        if(current instanceof HTMLScriptElement && current.async===false)events.push('initial');
        Promise.resolve().then(()=>events.push(document.currentScript===null?'queued':'stale'));
      </script>"#,
    );
    drain(&mut t, &mut sys);
    assert_eq!(
        t.document.title, "initial queued classic.js job load",
        "{:?} {}",
        t.session.fault, t.session.errors
    );
    assert_eq!(sys.requests, ["https://example.test/scripts/classic.js"]);
}

#[test]
fn late_script_load_survives_duplicate_registration_and_honors_snapshot_removal() {
    let _guard = JS_SLOT.lock().unwrap_or_else(|e| e.into_inner());
    let mut sys = Broker::default();
    let mut tab = start(
        r#"<script>
        const script=document.createElement('script');
        const owner=new AbortController(), duplicate=new AbortController();
        const cancelled=new AbortController();
        let ran=false;
        window.onClassic=el=>{ran=el===script};
        function loaded(){
            cancelled.abort();
            document.title=ran && document.currentScript===null?'loaded':'wrong order';
        }
        script.addEventListener('load',loaded,{signal:owner.signal});
        script.addEventListener('load',loaded,{signal:duplicate.signal});
        script.addEventListener('load',()=>document.title='cancelled',{signal:cancelled.signal});
        script.src='./scripts/classic.js';
        document.head.appendChild(script);
        duplicate.abort();
        </script>"#,
    );
    drain(&mut tab, &mut sys);
    assert_eq!(sys.requests, ["https://example.test/scripts/classic.js"]);
    assert_eq!(tab.session.fault, None);
    assert_eq!(tab.session.errors, 0);
    assert_eq!(tab.document.title, "loaded");
}

#[test]
fn late_module_uses_its_final_base_and_waits_for_async_evaluation() {
    let _guard = JS_SLOT.lock().unwrap_or_else(|e| e.into_inner());
    let mut sys = Broker::default();
    let mut t = start(
        r#"
      <script>
        const script=document.createElement('script');
        script.type='module';
        script.src='./scripts/late.mjs';
        script.onload=()=>document.title=String(globalThis.ready);
        script.onerror=()=>document.title='load failure';
        document.head.appendChild(script);
      </script>"#,
    );
    drain(&mut t, &mut sys);
    assert_eq!(
        sys.requests,
        [
            "https://example.test/scripts/late.mjs",
            "https://example.test/scripts/value.mjs",
            "https://example.test/answer"
        ]
    );
    assert_eq!(
        t.document.title, "module:oktrue",
        "{:?} {}",
        t.session.fault, t.session.errors
    );
}

#[test]
fn late_scripts_reject_errors_credentials_redirect_bad_mime_and_inert_markup() {
    let _guard = JS_SLOT.lock().unwrap_or_else(|e| e.into_inner());
    let mut sys = Broker::default();
    let mut t = start(
        r#"
      <section id='entry'></section>
      <script>
        let failed=0;
        const pane=document.getElementById('entry');
        pane.innerHTML='<script src="/forbidden"><'+'/script>';
        const template=document.createElement('template');
        template.innerHTML='<script src="/forbidden"><'+'/script>';
        pane.append(template.content.cloneNode(true));
        for(const src of ['/answer','/other','https://auth@elsewhere.test/path','file:///docs/key',
                           'https://elsewhere.test/other','/scripts/failure.mjs']){
            const script=document.createElement('script');
            script.type='module';
            script.src=src;
            script.addEventListener('error',()=>document.title='failed '+(++failed));
            script.onload=()=>fetch('/forbidden');
            document.head.appendChild(script);
        }
      </script>"#,
    );
    drain(&mut t, &mut sys);
    assert_eq!(
        t.document.title, "failed 6",
        "{:?} {}",
        t.session.fault, t.session.errors
    );
    assert_eq!(sys.requests.len(), 3);
    assert!(
        sys.requests
            .iter()
            .all(|s| s.starts_with("https://example.test/"))
    );
}

#[test]
fn late_script_requests_are_owned_by_the_originating_tab_and_cancel_on_navigation() {
    let _guard = JS_SLOT.lock().unwrap_or_else(|e| e.into_inner());
    let mut sys = Broker::default();
    let create = || {
        start(
            r#"<script>
      function onClassic(el){document.title='ran '+el.id;}
      const script=document.createElement('script');
      script.id='active';
      document.head.appendChild(script);
      Promise.resolve().then(()=>script.setAttribute('src','/scripts/classic.js'));
    </script>"#,
        )
    };
    let mut first = create();
    let mut second = create();
    for _ in 0..256 {
        first.poll(&mut sys);
        if !sys.routes.is_empty() {
            break;
        }
    }
    assert_eq!(sys.routes.len(), 1);
    first.navigate("orbita:home", &mut sys);
    assert!(sys.routes.is_empty());
    assert_eq!(sys.cancelled, ["https://example.test/scripts/classic.js"]);
    drain(&mut second, &mut sys);
    assert_eq!(second.document.title, "ran active");
    assert_ne!(first.document.title, "ran active");
    assert_eq!(sys.requests.len(), 2);
}

#[test]
fn ordered_chunks_wait_for_their_predecessor_without_blocking_async_chunks() {
    let _guard = JS_SLOT.lock().unwrap_or_else(|e| e.into_inner());
    let mut t = start(
        r#"<script>
      window.line='';
      for(const path of ['slow','second','unlock']){
        const script=document.createElement('script');
        script.src='/scripts/'+path+'.js';
        script.async=path==='unlock';
        document.head.appendChild(script);
      }
    </script>"#,
    );
    let mut sys = Broker::default();
    drain(&mut t, &mut sys);
    assert_eq!(sys.requests.len(), 4);
    assert_eq!(
        t.document.title, "a12",
        "{:?} {}",
        t.session.fault, t.session.errors
    );
}

#[test]
fn dynamic_modules_require_real_permission_integrity_and_credential_free_transport() {
    let _guard = JS_SLOT.lock().unwrap_or_else(|e| e.into_inner());
    for (allow, mode, integrity_source, requested, runs) in [
        (true, "anonymous", EXTERNAL_SCRIPT, true, true),
        (false, "anonymous", EXTERNAL_SCRIPT, false, false),
        (true, "use-credentials", EXTERNAL_SCRIPT, false, false),
        (true, "anonymous", EXTERNAL_STYLE, true, false),
    ] {
        let mut sys = Broker::default();
        let markup = alloc::format!(
            r#"<script>
            const el=document.createElement('script');
            el.type='module';el.crossOrigin='{mode}';el.integrity='{}';
            el.src='https://static.example.net/app.mjs';
            el.onerror=()=>document.title='blocked';
            document.head.appendChild(el);
        </script>"#,
            integrity(integrity_source)
        );
        let mut tab = secure_page(&markup, allow);
        drain(&mut tab, &mut sys);
        assert_eq!(!sys.requests.is_empty(), requested);
        assert_eq!(
            tab.document.title,
            if runs { "Coast sunny" } else { "blocked" },
            "{:?} {}",
            tab.session.fault,
            tab.session.errors
        );
        assert_eq!(tab.resources.foreign_scripts, runs);
    }
}

#[test]
fn late_route_loads_linked_styles_after_a_full_classic_script_fanout() {
    let _guard = JS_SLOT.lock().unwrap_or_else(|e| e.into_inner());
    let mut sys = Broker::default();
    let mut html = String::from(
        r#"<link rel=stylesheet href=/style.css><script>
            let count=0;
            function onClassic(el) {
                if(!(el instanceof HTMLScriptElement)) throw Error("script identity");
                count++;
            }
        </script>"#,
    );
    html.push_str(&"<script src=/scripts/classic.js></script>".repeat(109));
    html.push_str(
        r#"<script>
        const add=(tag,src,integrity="")=>new Promise(resolve=>{
            const el=document.createElement(tag);
            if(tag==="link") {
                el.rel="stylesheet";
                el.href=src;
                if(integrity) el.setAttribute("integrity",integrity);
            } else el.src=src;
            el.onload=el.onerror=e=>resolve(e.type);
            document.head.appendChild(el);
        });
        const styles=Promise.all([
            add("link","file:///blocked"),
            add("link","/blocked.css","invalid"),
            add("link","/styles/ports.css"),
            add("link","/answer"),
            add("link","/excess.css")
        ]);
        const scripts=Promise.all(Array.from({length:16},()=>add("script","/scripts/classic.js")));
        Promise.all([styles,scripts]).then(([css,js])=>{
            document.title=[count,js.filter(x=>x==="load").length,...css].join("/");
        });
    </script>"#,
    );
    let mut tab = start(&html);
    drain(&mut tab, &mut sys);
    assert_eq!(tab.session.fault, None);
    assert_eq!(tab.session.errors, 0);
    assert_eq!(tab.document.title, "125/16/error/error/load/error/error");
    assert_eq!(tab.document.styles.len(), 2);
    assert_eq!(tab.resources.admission_counts(), (128, 0));
    assert_eq!(sys.requests.len(), 128);
}

#[test]
fn dynamic_stylesheets_settle_loader_promises_without_image_loading() {
    let _guard = JS_SLOT.lock().unwrap_or_else(|e| e.into_inner());
    let mut sys = Broker::default();
    let mut tab = start(
        r#"<button id=run>Wait</button>
        <script>
          let events = 0;
          const sheet=href=>new Promise(resolve=>{
            const link=document.createElement("link");
            link.rel="stylesheet";
            link.href=href;
            document.head.appendChild(link);
            const done=e=>{
              if(e.target!==link || e.bubbles) throw Error("invalid event");
              events++;
              resolve(e.type);
            };
            link.addEventListener("load",done);
            link.addEventListener("error",done);
          });
          Promise.all([sheet("/style.css"),sheet("/answer"),sheet("file:///not-a-sheet")]).then(rows=>{
            document.title=events+" "+rows.join(" ");
            document.getElementById("run").textContent="Ready";
          });
        </script>"#,
    );
    tab.prefs.images = false;
    drain(&mut tab, &mut sys);
    assert_eq!(
        tab.document.title, "3 load error error",
        "{:?} {} {:?}",
        tab.session.fault, tab.session.errors, sys.requests
    );
    assert_eq!(tab.document.styles.len(), 1);
    assert_eq!(sys.requests.len(), 2);
    assert_eq!(tab.session.errors, 0);
}

#[test]
fn split_module_graph_reuses_hints_and_has_a_hard_stop_without_starving_fetch() {
    let _guard = JS_SLOT.lock().unwrap_or_else(|e| e.into_inner());
    let mut markup = String::new();
    for i in 0..40 {
        markup.push_str(&alloc::format!(
            "<link rel=modulepreload href='/scripts/value.mjs?part={i}'>"
        ));
    }
    markup.push_str(
        r#"<script type=module>
            let loaded = 0;
            try {
                for (let i = 0; i < 66; i++) {
                    const mod = await import('/scripts/value.mjs?part=' + i);
                    if (mod.value === 'module:') loaded++;
                }
            } catch {
                document.title = loaded + ':' + await (await fetch('/answer')).text();
            }
        </script>"#,
    );
    let mut tab = start(&markup);
    let mut sys = Broker::default();
    let mut ui = Ui::new();
    frame(&mut tab, &mut sys, &mut ui, 390, None, false);
    drain(&mut tab, &mut sys);
    assert_eq!(tab.session.fault, None);
    assert_eq!(tab.session.errors, 0);
    assert_eq!(tab.document.title, "64:ok");
    assert_eq!(sys.requests.len(), 65);
    assert!(sys.requests.last().unwrap().ends_with("/answer"));
}

#[test]
fn late_scripts_allow_message_channel_animation_and_mse_to_run_between_chunks() {
    let _guard = JS_SLOT.lock().unwrap_or_else(|e| e.into_inner());
    for media in [false, true] {
        let mut sys = Broker::default();
        let mut t = start(&alloc::format!(
            r#"
            <video id=v muted></video>
            <script>
            const media={media}, channel=new MessageChannel();
            let ran=0, message=null, frame=null, open=media?null:0;
            function update() {{
                if(ran===16 && message!==null && frame!==null && open!==null)
                    document.title=[ran,message,frame,open].join("/");
            }}
            function chunk(n) {{
                if(n!==ran++) throw Error("script order");
                update();
            }}
            channel.port1.onmessage=()=>{{message=ran;update();}};
            channel.port2.postMessage(1);
            requestAnimationFrame(()=>{{frame=ran;update();}});
            if(media) {{
                const source=new MediaSource();
                source.onsourceopen=()=>{{open=ran;update();}};
                document.getElementById("v").src=URL.createObjectURL(source);
            }}
            for(let i=0;i<16;++i) {{
                const el=document.createElement("script");
                el.text="chunk("+i+")";
                document.head.appendChild(el);
            }}
            </script>"#
        ));
        drain(&mut t, &mut sys);
        assert_eq!(t.session.fault, None);
        assert_eq!(t.session.errors, 0);
        let turns: Vec<_> = t
            .document
            .title
            .split('/')
            .map(|v| v.parse::<u32>().unwrap())
            .collect();
        assert_eq!(turns.len(), 4);
        assert_eq!(turns[0], 16);
        assert!(turns[1] <= 4 && turns[2] <= 4 && turns[3] <= 1, "{turns:?}");
        assert!(sys.requests.is_empty());
    }
}
