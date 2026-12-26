//! End to end tests through the real script realm, worker and page renderer.
use super::*;

fn scanout(ui: &mut Ui, width: u32) -> Vec<u32> {
    ui.p.end_frame();
    let (frame, atlas) = ui.p.frame_and_atlas();
    let mut sw = crate::gfx::soft::SoftRenderer::new(width, 750);
    let mut pixels = vec![0u32; (width * 750) as usize];
    sw.render(frame, atlas, &mut pixels, width as usize);
    pixels
}

fn present(t: &mut Tab, sys: &mut Broker, ui: &mut Ui, width: u32) {
    frame(t, sys, ui, width, None, false);
    drain(t, sys);
    frame(t, sys, ui, width, None, false);
    assert_eq!(t.session.fault, None);
    assert_eq!(t.session.errors, 0);
    assert!(sys.requests.is_empty());
}

#[test]
fn static_rgba_roundtrip_and_event_repaint_reach_the_same_dom_surface() {
    let _slot = JS_SLOT.lock().unwrap();
    let mut sys = Broker::default();
    let mut ui = Ui::new();
    ui.touch = true;
    let mut t = start(
        r##"<body>
      <canvas id="plot" width="8" height="4" style="display:block;width:240px;height:120px">fallback</canvas>
      <button id="edit">Change</button>
      <script>
        const c=document.getElementById('plot');
        const a=c.getContext('2d');
        if(!(c instanceof HTMLCanvasElement) || !(a instanceof CanvasRenderingContext2D) ||
           a.canvas!==c || c.getContext('webgl')!==null) throw Error('type');
        a.fillStyle='#2468bc';
        a.fillRect(0,0,c.width,c.height);
        const pair=a.getImageData(0,0,2,1);
        if (String(pair.data)!=='36,104,188,255,36,104,188,255') throw Error('readback');
        if(!c.toDataURL().startsWith('data:image/png;base64,iVBORw0KGgo'))throw Error('PNG');
        document.title='Blue';
        document.querySelector('#edit').addEventListener('click',()=>{
            a.clearRect(0,0,8,4);
            pair.data[0]=241;
            a.putImageData(pair,0,0);
            document.title='Red';
        });
      </script></body>"##,
    );
    present(&mut t, &mut sys, &mut ui, 390);
    assert_eq!(t.document.title, "Blue");
    assert_eq!(t.resources.canvases.len(), 1);
    let (&key, photo) = t.resources.canvases.iter().next().unwrap();
    assert_eq!(photo.dimensions(), (8, 4));
    assert!(photo.image.1.is_opaque());
    let canvas = button(&t, &ui, "plot");
    assert!(
        (canvas.w - 240.).abs() < 1. && (canvas.h - 120.).abs() < 1.,
        "{canvas:?}"
    );
    let center = canvas.center();
    let sample = (center.y as usize) * 390 + center.x as usize;
    let painted = scanout(&mut ui, 390);
    // The compositor's nested opacity and interpolation round to whole
    // channels. The script itself checks the exact unmixed RGBA bytes.
    let [_, r, g, b] = painted[sample].to_be_bytes();
    assert!(
        r.abs_diff(36) <= 3 && g.abs_diff(104) <= 3 && b.abs_diff(188) <= 3,
        "a live frame must reach the compositor"
    );
    let edit = button(&t, &ui, "edit");
    click(&mut t, &mut sys, &mut ui, 390, edit.center());
    present(&mut t, &mut sys, &mut ui, 390);
    assert_eq!(t.document.title, "Red");
    assert!(!t.resources.canvases[&key].image.1.is_opaque());
    let cleared = scanout(&mut ui, 390);
    assert_ne!(cleared[sample], painted[sample]);
    // The unfilled area must expose the page beneath the transparent image.
    assert_eq!(cleared[sample], cleared[sample + 150]);
}

#[test]
fn detached_surface_only_commits_when_inserted_and_retires_on_removal() {
    let _slot = JS_SLOT.lock().unwrap();
    let mut sys = Broker::default();
    let mut ui = Ui::new();
    let mut t = start(
        r#"<body><button id="erase">Discard</button><script>
        const c=document.createElement('canvas');
        c.width=12;c.height=6;
        c.getContext('2d').fillRect(0,0,8,2);
        document.body.appendChild(c);
        document.querySelector('#erase').onclick=()=>c.remove();
        const hidden=document.createElement('canvas');
        hidden.width=1;hidden.height=1;
        hidden.getContext('2d').fillRect(0,0,1,1);
    </script></body>"#,
    );
    present(&mut t, &mut sys, &mut ui, 950);
    assert_eq!(t.resources.canvases.len(), 1);
    assert_eq!(
        t.resources.canvases.values().next().unwrap().dimensions(),
        (12, 6)
    );
    let point = button(&t, &ui, "erase").center();
    click(&mut t, &mut sys, &mut ui, 950, point);
    present(&mut t, &mut sys, &mut ui, 950);
    assert!(t.resources.canvases.is_empty());
}
