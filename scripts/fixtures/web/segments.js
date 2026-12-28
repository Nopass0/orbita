// One attached MediaSource, with either an interleaved movie or a pair
// of separate fMP4 tracks, or a WebM header followed by two Clusters.
// Only fetch supplies bytes to the source.
(() => {
    const video = document.getElementById("screenvideo");
    const mode = video.getAttribute("data-tracks");
    const splitWebm = mode === "webm-paired";
    const packetCodec = mode === "fmp4-vp9" ? "vp9" : mode === "fmp4-av1" ? "av1" : null;
    const pictureDir = packetCodec ? "/fmp4/" + packetCodec : "/dash";
    const paired = splitWebm || mode === "paired" || !!packetCodec;
    const ranged = mode === "ranged";
    const large = mode === "large";
    const webm = splitWebm || mode === "webm";
    const source = window.segments = new MediaSource();
    const url = URL.createObjectURL(source);
    const status = document.getElementById("status");

    async function read(path) {
        const response = await fetch(path);
        if (!response.ok) throw new Error(path);
        return response.arrayBuffer();
    }
    function append(buffer, data) {
        return new Promise((resolve, reject) => {
            let phase = 0;
            buffer.onupdatestart = () => { if (buffer.updating) phase = 1; };
            buffer.onupdate = () => { if (phase === 1 && !buffer.updating) phase = 2; };
            buffer.onerror = buffer.onabort = reject;
            buffer.onupdateend = () => phase === 2 ? resolve() : reject(new Error("event order"));
            buffer.appendBuffer(data);
        });
    }
    async function appendLarge(buffer, last) {
        const part = await read(last ? "/hls/part1.m4s" : "/hls/part0.m4s");
        if (part.byteLength <= 256 * 1024) throw new Error("small fragment");
        let starts = 0, ends = 0;
        const start = () => starts++;
        const end = () => ends++;
        buffer.addEventListener("updatestart", start);
        buffer.addEventListener("updateend", end);
        await append(buffer, part);
        buffer.removeEventListener("updatestart", start);
        buffer.removeEventListener("updateend", end);
        if (starts !== 1 || ends !== 1 || buffer.updating) throw new Error("split update");
    }
    async function interval(buffer, last) {
        const edge = Number(video.getAttribute("data-edge"));
        const total = Number(video.getAttribute("data-total"));
        const start = last ? edge : 0;
        const stop = last ? total : edge;
        const range = last ? "bytes=" + start + "-" : "bytes=0-" + (stop - 1);
        const response = await fetch("/reel.mp4", {headers: {Range: range}});
        if (response.status !== 206 ||
            response.headers.get("Content-Range") !== "bytes " + start + "-" + (stop - 1) + "/" + total ||
            Number(response.headers.get("Content-Length")) !== stop - start) {
            throw new Error("Expected a partial response");
        }
        let count = 0, bytes = 0;
        for await (const chunk of response.body) {
            bytes += chunk.length;
            await append(buffer, chunk);
            count++;
        }
        if (!response.bodyUsed || response.body.locked || bytes !== stop - start || (!last && count < 2)) {
            throw new Error("Partial body");
        }
    }
    async function load() {
        URL.revokeObjectURL(url);
        const videoType = packetCodec === "vp9" ? 'video/mp4; codecs="vp09.00.10.08"' :
                          packetCodec === "av1" ? 'video/mp4; codecs="av01.0.00M.08"' :
                          splitWebm ? 'video/webm; codecs="vp9"' :
                          webm ? 'video/webm; codecs="vp9,opus"' : paired ? 'video/mp4; codecs="avc1.64000a"' :
                                   'video/mp4; codecs="avc1.64000a,mp4a.40.2"';
        const audioType = splitWebm ? 'audio/webm; codecs="opus"' : 'audio/mp4; codecs="mp4a.40.2"';
        if (!MediaSource.isTypeSupported(videoType) ||
            (paired && !MediaSource.isTypeSupported(audioType))) throw new Error("codec");
        source.duration = 2;
        const picture = source.addSourceBuffer(videoType);
        const sound = paired ? source.addSourceBuffer(audioType) : null;
        if (splitWebm) {
            const [v, a] = await Promise.all([read("/webm/video-1"), read("/webm/audio-1")]);
            await Promise.all([append(picture, v), append(sound, a)]);
        } else if (webm) {
            await append(picture, await read("/webm/init"));
            if (picture.buffered.length) throw new Error("metadata without frames");
            const first = await read("/webm/cluster-1");
            await append(picture, new Uint8Array(first, 0, 3));
            if (picture.buffered.length) throw new Error("short Cluster");
            await append(picture, new DataView(first, 3));
        } else if (large) {
            await append(picture, await read("/hls/init.mp4"));
            if (picture.buffered.length) throw new Error("metadata without frames");
            await appendLarge(picture, false);
        } else if (ranged) {
            await interval(picture, false);
        } else if (paired) {
            const init = await Promise.all([read(pictureDir + "/init-0.m4s"), read("/dash/init-1.m4s")]);
            await Promise.all([append(picture, init[0]), append(sound, init[1])]);
            await append(picture, await read(pictureDir + "/part-0-1.m4s"));
            await append(sound, await read("/dash/part-1-1.m4s"));
            await append(sound, await read("/dash/part-1-2.m4s"));
        } else {
            await append(picture, await read("/hls/init.mp4"));
            const first = await read("/hls/part0.m4s");
            await append(picture, new Uint8Array(first, 0, 5));
            if (picture.buffered.length) throw new Error("short header");
            await append(picture, new DataView(first, 5));
        }
        const edge = picture.buffered.end(0);
        const firstGroup = webm ? edge > 0.94 && edge < 1.03 :
                             paired ? edge === 1 : edge >= 0.66 && edge <= 0.70;
        if (!video.paused || !firstGroup ||
            video.buffered.end(0) !== edge ||
            source.activeSourceBuffers.length !== (paired ? 2 : 1)) throw new Error("buffer");
        status.textContent = "First frames ready";
        await fetch("/studio-buffering");
        if (splitWebm) {
            const [v, a] = await Promise.all([read("/webm/video-2"), read("/webm/audio-2")]);
            await Promise.all([append(sound, a), append(picture, v)]);
        } else if (webm) {
            await append(picture, await read("/webm/cluster-2"));
        } else if (large) {
            await appendLarge(picture, true);
        } else if (ranged) {
            await interval(picture, true);
        } else if (paired) {
            await append(picture, await read(pictureDir + "/part-0-2.m4s"));
            await append(sound, await read("/dash/part-1-3.m4s"));
        } else {
            await append(picture, await read("/hls/part1.m4s"));
        }
        if (picture.buffered.end(0) !== 2 || !video.paused) throw new Error("end");
        source.endOfStream();
    }
    source.addEventListener("sourceopen", () => {
        load().catch(error => {
            status.textContent = "Load failed";
            document.title = "Load failed " + error.message;
        });
    });
    source.addEventListener("sourceended", () => {
        video.dispatchEvent(new Event("buffercomplete"));
    });
    video.src = url;
})();
