#!/usr/bin/env python3
"""Exercise camera, gallery, photo, video and browser rotation on a real phone scanout.

The guest always presents a 480x1040 framebuffer. Save the raw physical
screenshots and their logical 1040x480 views for inspection. Input is
sent via the same absolute tablet as an interactive Orbita VM.
"""
from pathlib import Path
import runpy
import socket
import tempfile
import threading

from PIL import Image, ImageChops, ImageStat

from gui_fixture import actions, arguments, run

hub = runpy.run_path(str(Path(__file__).with_name("qemu-sensors.py")))
camera = runpy.run_path(str(Path(__file__).with_name("qemu-camera.py")))


def exercise(qmp, out, root, reader, source):
    phone = hub["Phone"](qmp, out, root)
    hub["marker"](phone, "sensor samples available=true")
    home = phone.frame("home")

    def launch(x, y):
        phone.tap(x, y)
        phone.settle(2)

    def upright():
        hub["tilt"](phone, "portrait", 0)
        phone.swipe(240, 1030, 240, 530)
        phone.settle(2)
        phone.frame("returned", lambda f: hub["fraction"](f, home, (28, 320, 450, 540)) < .05)

    def capture(name, angle):
        phone.settle(2)
        physical = Image.frombytes("RGB", (480, 1040), phone.frame(name))
        turn = Image.Transpose.ROTATE_90 if angle == 90 else Image.Transpose.ROTATE_270
        logical = physical.transpose(turn)
        logical.save(out / (name + "-logical.ppm"))
        center = logical.crop((340, 150, 700, 338))
        if max(ImageStat.Stat(center).stddev) < 4:
            raise AssertionError(f"{name} did not show media")
        return logical

    def tilt(name, angle):
        hub["tilt"](phone, "right" if angle == 90 else "left", angle)
        return capture(name, angle)

    launch(78, 587)
    source.wait(5, phone.log)
    phone.frame("camera-portrait")
    first = tilt("camera-right", 90)
    # Logical shutter center (979, 238). Validate the guest's actual file.
    key, _, _, persisted = actions(qmp, out, root, reader, "landscape")
    phone.tap(241, 979)
    persisted("Изображения/IMG-1.jpg", source.images[12])
    second = tilt("camera-left", 270)
    # A static input and identical aspect ratio must preserve the viewfinder.
    delta = ImageChops.difference(first, second).crop((340, 175, 700, 316))
    if max(ImageStat.Stat(delta).mean) > 3:
        raise AssertionError("camera image changed after left rotation")
    upright()
    seen = len(source.requests)

    launch(185, 360)
    phone.frame("library-portrait")
    first = tilt("library-right", 90)
    # Logical (68, 176) maps to physical (303, 68) after a right turn.
    phone.tap(303, 68)
    photo = capture("viewer-right", 90)
    if max(ImageStat.Stat(ImageChops.difference(photo, first)).mean) < 12:
        raise AssertionError("rotated tap failed to open the first photo")
    tilt("viewer-left", 270)
    upright()
    if len(source.requests) != seen:
        raise AssertionError("the hidden camera continued to request images")

    # The stock grid has one Media icon. Resume it and leave the still
    # viewer. The video destination filters the seeded folder to chart.mp4
    # and light.avi. The latter is the same four-second spiral as the demo.
    launch(185, 360)
    key("g")
    phone.settle(2)
    launch(205, 949)
    phone.frame("library-videos")
    launch(238, 202)
    phone.frame("video-portrait")
    previous = tilt("video-left", 270)
    # On the other side the same physical device reports (y, 1039 - x).
    # Seek from the end of the selected file to the first third of the movie.
    phone.tap(387, 628)
    seek = capture("video-seek", 270)
    changed = ImageChops.difference(previous, seek).crop((320, 100, 730, 190))
    if max(ImageStat.Stat(changed).mean) < 8:
        raise AssertionError("a tap on the rotated seek rail did not change the picture")
    tilt("video-right", 90)
    upright()

    launch(78, 360)
    tilt("browser-right", 90)
    upright()

    text = phone.log.read_text(errors="replace")
    if text.count("UEFI entry reached") != 1 or "PANIC:" in text or "Exception Type" in text:
        raise AssertionError("guest restarted or stopped")
    if source.error:
        raise source.error
    print(f"MEDIA_ROTATION_PASS camera={seen} sensors={hub['sensors'].count}", flush=True)


def main():
    args = arguments(__doc__).parse_args()
    with tempfile.TemporaryDirectory() as tmp, socket.socket(socket.AF_UNIX) as cam, \
            socket.socket(socket.AF_UNIX) as sensor:
        paths = [str(Path(tmp) / name) for name in ("camera", "sensors")]
        for listener, path in zip((cam, sensor), paths):
            listener.bind(path)
            listener.listen(1)
            listener.settimeout(35)
        source = camera["Source"]()
        workers = [threading.Thread(target=source.serve, args=(cam,), daemon=True),
                   threading.Thread(target=hub["sensor_server"], args=(sensor,), daemon=True)]
        for worker in workers:
            worker.start()
        ports = ["-device", "virtio-serial-pci,id=handset,max_ports=4"]
        for name, nr, path in zip(("camera", "sensors"), (3, 2), paths):
            ports += ["-chardev", f"socket,id={name},path={path.replace(',', ',,')},server=off",
                      "-device", f"virtserialport,bus=handset.0,nr={nr},name=org.orbita.{name}.v1,chardev={name}"]
        try:
            run(args, lambda *a: exercise(*a, source), seed="seed-media", portrait=True, devices=ports)
        finally:
            for worker in workers:
                worker.join(timeout=4)


if __name__ == "__main__":
    main()
