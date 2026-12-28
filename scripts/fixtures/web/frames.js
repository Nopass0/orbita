// Use the page's actual halfway seek. Metadata must describe the picture
// submitted by the native video surface, including when playback is paused.
const keepSourcePitch = !clip.hasAttribute("data-resample");
clip.addEventListener("seeking", () => {
    if (clip.currentTime !== 1) return;
    if (clip.preservesPitch !== true) throw Error("pitch default");
    if (!keepSourcePitch) clip.preservesPitch = false;
    clip.playbackRate = 1.25;
    let cancelledRan = false;
    const cancelled = clip.requestVideoFrameCallback(() => { cancelledRan = true; });
    clip.cancelVideoFrameCallback(cancelled);
    clip.requestVideoFrameCallback((now, frame) => {
        const quality = clip.getVideoPlaybackQuality();
        if (!cancelledRan && clip.preservesPitch === keepSourcePitch &&
            quality instanceof VideoPlaybackQuality && quality.creationTime === now &&
            quality.totalVideoFrames === frame.presentedFrames && quality.droppedVideoFrames === 0 &&
            frame.mediaTime === 1 && frame.presentedFrames > 1 &&
            frame.width === clip.videoWidth && frame.height === clip.videoHeight &&
            frame.presentationTime <= now && frame.expectedDisplayTime >= frame.presentationTime) {
            fetch("/studio-frame");
        }
    });
});
clip.addEventListener("ratechange", () => {
    if (clip.playbackRate === 1.25 && clip.preservesPitch === keepSourcePitch) fetch("/studio-rate");
});
