use super::*;
use orbita_sdk::view::workspace::document::Page;
use std::{
    io::{BufRead, BufReader, Write},
    net::TcpListener,
    thread,
    time::Duration,
};

fn page(browser: &mut Browser, event: &str, data: &str) -> Page {
    Page::decode(&browser.handle(event, data)).unwrap()
}

fn fixture(input: &str) -> Browser {
    let mut browser = Browser::new(None, Language::English);
    browser.document = html::render(
        net::Response {
            status: 200,
            url: Url::parse("https://example.org/demo").unwrap(),
            content_type: "text/html".into(),
            meta: Default::default(),
            body: input.as_bytes().to_vec(),
        },
        Language::English,
    );
    browser
}

fn text(page: &Page) -> String {
    page.runs.iter().map(|r| r.text.trim()).collect()
}

fn index(page: &Page, role: Role) -> String {
    page.runs
        .iter()
        .position(|r| r.role == role)
        .unwrap_or_else(|| panic!("missing {role:?}: {page:?}"))
        .to_string()
}

#[test]
fn click_state_capture_and_prevent_default_survive_multiple_round_trips() {
    let mut b = fixture(
        r#"<button id="count">Count</button><p id="answer">ready</p>
        <a href="/unused">cancel</a><script>
        let n=0;
        const p=document.querySelector('#answer');
        document.addEventListener('click',()=>p.textContent='start ',true);
        document.querySelector('#count').onclick=()=>p.append(String(++n));
        document.querySelector('a').addEventListener('click',e=>{e.preventDefault();p.textContent='cancelled';});
        </script>"#,
    );
    let button = index(&b.document.page, Role::Submit);
    for n in 1..=3 {
        let result = page(&mut b, "event", &button);
        assert!(text(&result).contains(&format!("start {n}")), "{result:?}");
        assert!(b.past.is_empty());
    }
    let link = index(&b.document.page, Role::Link);
    assert!(text(&page(&mut b, "link", &link)).contains("cancelled"));
    let output = page(&mut b, "devtools", "source\n0\nlet n=0");
    assert!(text(&output).contains("let n=0"));
    let tree = page(&mut b, "devtools", "elements\n0\n");
    assert!(!text(&tree).contains("data-oid"));
    page(&mut b, "open", HOME);
    assert!(b.document.live.is_none());
    assert!(b.cache.restore("https://example.org/demo").is_none());
}

#[test]
fn forms_handle_quoted_unicode_input_inline_and_registered_events() {
    let mut b = fixture(
        r#"<form id="f"><input name="q" value="old"><button>Go</button></form>
        <p id="answer"></p>
        <script>
        const f=document.getElementById("f");
        let notifications=0;
        f.addEventListener("input",()=>notifications++);
        f.onsubmit=e=>{
            e.preventDefault();
            const v=new FormData(f).get("q");
            document.querySelector('#answer').textContent=notifications+":"+v;
            f.elements[0].value=v.toUpperCase();
        };
        </script>"#,
    );
    let field = index(&b.document.page, Role::Field);
    let submit = index(&b.document.page, Role::Submit);
    let input = "Мир \" + 1";
    let result = page(&mut b, "event", &format!("{submit}\n{field}\t{input}"));
    assert!(text(&result).contains(&format!("1:{input}")), "{result:?}");
    assert!(result.runs.iter().any(|r| r.target.ends_with("МИР \" + 1")));
    let result = page(&mut b, "event", &format!("{field}\n{field}\tEnter"));
    assert!(text(&result).contains("2:Enter"), "{result:?}");
    let mut inline = fixture(r#"<button onclick="this.textContent='clicked'">old</button>"#);
    assert_eq!(text(&page(&mut inline, "event", "0")), "clicked");
}

fn control(browser: &Browser, label: &str) -> String {
    browser
        .document
        .page
        .runs
        .iter()
        .position(|run| run.role == Role::Submit && run.text.contains(label))
        .unwrap_or_else(|| panic!("missing {label}: {:?}", browser.document.page))
        .to_string()
}

#[test]
fn choice_controls_dispatch_events_and_revert_cancelled_clicks() {
    let mut b = fixture(
        r#"
        <form>
        <input type="checkbox" name="star" aria-label="Star">
        <input type="radio" name="side" value="left" checked>
        <input type="radio" name="side" value="right">
        <input type="radio" name="side" value="cancel" onclick="return false">
        <select name="lang" aria-label="Язык"><option value="ru">Русский<option disabled>Skip<option value="en">English</select>
        <button>Save</button></form><p></p>
        <script>
          const f=document.forms[0], p=document.querySelector("p");
          let log="";
          f.oninput=()=>log+="I";
          f.onchange=()=>log+="C";
          f.onsubmit=e=>{
            e.preventDefault();
            p.textContent=log+" "+new URLSearchParams(new FormData(f))+" "+f.querySelector("input:checked").value;
          };
        </script>
    "#,
    );
    for label in [
        "[ ] Star",
        "( ) right",
        "( ) cancel",
        "Язык · Русский",
        "Save",
    ] {
        let i = control(&b, label);
        page(&mut b, "event", &i);
    }
    let result = text(&b.document.page);
    assert!(
        result.contains("[x] Star") && result.contains("(•) right"),
        "{result}"
    );
    assert!(
        result.contains("Язык · English") && !result.contains("Skip"),
        "{result}"
    );
    assert!(
        result.contains("ICICIC star=on&side=right&lang=en on"),
        "{result}"
    );
}

#[test]
fn scriptless_get_choices_keep_entered_text_and_submit_with_the_named_button() {
    let (origin, worker) = server(vec![
        ("/", "text/html",r#"<form action="/results?old=1">
            <input name="q" value="before"><input type="checkbox" name="tag" value="rust">
            <select name="view"><option>One</option><option selected value="two">Second</option></select>
            <input type="password" name="password" value="secret">
            <input type="checkbox" name="disabled" disabled checked>
            <button name="go" value="find">Search</button></form>"#.into()),
        ("/results?q=abc+%26+x&tag=rust&view=two&go=find", "text/html", "Results".into()),
    ]);
    let mut b = Browser::new(None, Language::English);
    let first = page(&mut b, "open", &origin);
    let field = index(&first, Role::Field);
    assert!(
        first
            .runs
            .iter()
            .any(|run| run.target.ends_with("\tbefore"))
    );
    let toggle = control(&b, "[ ] rust");
    let second = page(&mut b, "event", &format!("{toggle}\n{field}\tabc & x"));
    assert!(
        second
            .runs
            .iter()
            .any(|run| run.target.ends_with("\tabc & x"))
    );
    let result = page(&mut b, "event", &index(&second, Role::Field));
    worker.join().unwrap();
    assert_eq!(text(&result), "Results");
}

#[test]
fn rejected_fetches_are_observable_and_cannot_open_system_urls() {
    let mut b = fixture(
        r#"<button>Try</button><p></p><script>
        const b=document.querySelector('button');
        b.onclick=async()=>{
            const p=document.querySelector('p');
            for (const url of ['https://other.example/path','file:///etc/x','orbita:clear']){
                try { await fetch(url); } catch(e){ p.append('X'); }
            }
            try {await fetch('/x',{method:'POST'});}catch(e){p.append('Y');}
        };
        </script>"#,
    );
    assert_eq!(text(&page(&mut b, "event", "0")), "TryXXXY");
    assert!(b.past.is_empty());
    let mut blocked = fixture(
        "<meta http-equiv='Content-Security-Policy'><button onclick='this.remove()'>hidden</button>",
    );
    assert!(blocked.document.live.is_none());
    assert!(
        page(&mut blocked, "event", "0")
            .runs
            .iter()
            .all(|r| r.role != Role::Submit)
    );
}

fn server(files: Vec<(&'static str, &'static str, String)>) -> (String, thread::JoinHandle<()>) {
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    server.set_nonblocking(true).unwrap();
    let origin = format!("http://{}", server.local_addr().unwrap());
    let worker = thread::spawn(move || {
        for (path, mime, payload) in files {
            let start = Instant::now();
            let mut stream = loop {
                if let Ok((s, _)) = server.accept() {
                    break s;
                }
                assert!(
                    start.elapsed() < Duration::from_secs(4),
                    "no request for {path}"
                );
                thread::sleep(Duration::from_millis(2));
            };
            stream.set_nonblocking(false).unwrap();
            let mut lines = BufReader::new(&stream).lines();
            assert_eq!(
                lines.next().unwrap().unwrap(),
                format!("GET {path} HTTP/1.1")
            );
            while !lines.next().unwrap().unwrap().is_empty() {}
            write!(stream,"HTTP/1.1 200 OK\r\nContent-Type: {mime}\r\nContent-Length: {}\r\nCache-Control: public,max-age=55\r\nConnection: close\r\n\r\n{payload}",payload.len()).unwrap();
        }
    });
    (origin, worker)
}

#[test]
fn real_same_origin_external_sheet_script_and_json_fetch_reuse_fresh_assets() {
    let markup = r#"<link rel="stylesheet" href="/style.css"><style>.show{display:block}</style>
       <p class="ad">ad</p><p class="show">content</p>
       <button>Load</button><p id="result">waiting</p><script src="/app.js"></script>"#;
    let (origin, worker) = server(vec![
        ("/", "text/html", markup.into()),
        (
            "/app.js",
            "text/javascript",
            r#"document.querySelector('button').onclick=async()=>{
            const r=await fetch('/data');
            const json=await r.json();
            document.querySelector('#result').textContent=r.status+':'+json.count;
        }"#
            .into(),
        ),
        ("/style.css", "text/css", ".ad,.show{display:none}".into()),
        ("/data", "application/json", r#"{"count":42}"#.into()),
        ("/next", "text/html", markup.into()),
    ]);
    let mut b = Browser::new(None, Language::English);
    let first = page(&mut b, "open", &origin);
    assert_eq!(text(&first), "contentLoadwaiting", "{first:?}");
    let second = page(&mut b, "event", &index(&first, Role::Submit));
    assert_eq!(text(&second), "contentLoad200:42");
    let next = page(&mut b, "open", &format!("{origin}/next"));
    assert_eq!(text(&next), "contentLoadwaiting");
    worker.join().unwrap();
    let log = text(&page(&mut b, "devtools", "network\n0\n"));
    for s in ["CACHE  style", "CACHE  script", "fetch", "/data"] {
        assert!(log.contains(s), "{log}");
    }
}

#[test]
#[ignore = "requires local React 18 UMD packages in ORBITA_REACT_UMD"]
fn production_react_counter_click_runs_in_quickjs() {
    let root = std::env::var_os("ORBITA_REACT_UMD")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("../../target/react-check/node_modules"));
    let markup = r#"<div id="root"></div>
       <script src="/react.js"></script><script src="/dom.js"></script>
       <script>function Demo(){
         const [value,set]=React.useState(20);
         return React.createElement("button",{onClick:()=>set(v=>v+1)},String(value))
       } ReactDOM.createRoot(document.getElementById('root')).render(React.createElement(Demo));</script>"#;
    let (origin, worker) = server(vec![
        ("/", "text/html", markup.into()),
        (
            "/react.js",
            "application/javascript",
            fs::read_to_string(root.join("react/umd/react.production.min.js")).unwrap(),
        ),
        (
            "/dom.js",
            "application/javascript",
            fs::read_to_string(root.join("react-dom/umd/react-dom.production.min.js")).unwrap(),
        ),
    ]);
    let mut b = Browser::new(None, Language::English);
    let first = page(&mut b, "open", &origin);
    worker.join().unwrap();
    assert_eq!(text(&first), "20", "{first:?}");
    let button = index(&first, Role::Submit);
    assert_eq!(text(&page(&mut b, "event", &button)), "21");
    assert_eq!(text(&page(&mut b, "event", &button)), "22");
}
