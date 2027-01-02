package dev.orbita.adaptive;

import android.app.Activity;
import android.content.pm.ActivityInfo;
import android.os.Bundle;
import android.view.View;
import android.widget.TextView;

/** Let Android select the XML. The running Activity knows only its own request. */
public final class AdaptiveActivity extends Activity {
    private int turns;

    @Override protected void onCreate(Bundle saved) {
        super.onCreate(saved);
        if (saved != null) turns = saved.getInt("turns", -1);
        setContentView(R.layout.main);
        refresh();
    }

    @Override protected void onSaveInstanceState(Bundle out) {
        out.putInt("turns", turns);
        super.onSaveInstanceState(out);
    }

    private void refresh() {
        TextView status = (TextView) findViewById(R.id.status);
        int request = getRequestedOrientation();
        String mode;
        if (request == ActivityInfo.SCREEN_ORIENTATION_LANDSCAPE) {
            mode = "Landscape";
        } else if (request == ActivityInfo.SCREEN_ORIENTATION_PORTRAIT) {
            mode = "Portrait";
        } else {
            mode = "Auto";
        }
        status.setText(mode + "   Turns " + turns);
    }

    public void turn(View unused) {
        ++turns;
        if (getRequestedOrientation() == ActivityInfo.SCREEN_ORIENTATION_LANDSCAPE) {
            setRequestedOrientation(ActivityInfo.SCREEN_ORIENTATION_PORTRAIT);
        } else {
            setRequestedOrientation(ActivityInfo.SCREEN_ORIENTATION_LANDSCAPE);
        }
        refresh();
    }

    public void follow(View unused) {
        setRequestedOrientation(ActivityInfo.SCREEN_ORIENTATION_UNSPECIFIED);
        refresh();
    }
}
