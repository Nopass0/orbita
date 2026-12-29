package actions;

import android.app.Activity;
import android.view.View;
import android.widget.Button;
import dev.orbita.capture.CaptureActivity;

public final class Open implements View.OnClickListener {
    public final CaptureActivity owner;

    public Open(CaptureActivity owner) {
        this.owner = owner;
    }

    @Override public final void onClick(View view) {
        ((Activity) owner).setTitle("Changed");
        ((Button) view).setText("Bound");
    }
}
