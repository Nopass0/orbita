// Run after the ordinary Plyr setup. Reuse its Halfway button for the
// first gesture only. A native Escape should restore the original player.
const pipButton = document.getElementById("mid");
let entered = false;
const testFloatingSeek = clip.hasAttribute("data-pip-seek");
let floatingPosition = 0;
if (testFloatingSeek) {
    // Do not write currentTime here. Only the system slider should move it.
    clip.addEventListener("timeupdate", () => {
        if (entered && !floatingPosition && document.pictureInPictureElement === clip &&
            clip.paused && clip.muted && clip.currentTime > 1.84 && clip.currentTime < 2) {
            floatingPosition = clip.currentTime;
            fetch("/studio-scrubbed");
        }
    });
}
clip.addEventListener("enterpictureinpicture", event => {
    entered = event.pictureInPictureWindow instanceof PictureInPictureWindow;
});
clip.addEventListener("leavepictureinpicture", () => {
    if (entered && document.pictureInPictureElement === null && clip.paused &&
        (!testFloatingSeek || floatingPosition > 0) && clip.currentTime === floatingPosition) {
        pipButton.onclick = () => { player.currentTime = player.duration / 2; };
        pipButton.textContent = "Halfway";
        fetch("/studio-inline");
    }
});
pipButton.textContent = "Float";
pipButton.onclick = async () => {
    const presentation = await clip.requestPictureInPicture();
    if (entered && presentation.width > 100 && presentation.height > 80 &&
        document.pictureInPictureElement === clip && clip.paused && clip.currentTime === 0) {
        fetch("/studio-floating");
    }
};
