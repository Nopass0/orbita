package dev.orbita.pad;

import android.app.Activity;
import android.os.Bundle;
import android.view.KeyEvent;
import android.widget.TextView;

public final class PadActivity extends Activity {
    private TextView label;
    private int taps;

    @Override protected void onCreate(Bundle state) {
        super.onCreate(state);
        label = new TextView(this);
        label.setText(R.string.intro);
        setContentView(label);
    }

    @Override public boolean onKeyDown(int code, KeyEvent event) {
        if (event.getAction() == KeyEvent.ACTION_DOWN && event.getKeyCode() == code) {
            if (event.getRepeatCount() == 0) taps++;
            label.setText(getString(R.string.pressed, code, event.getRepeatCount()));
            return true;
        }
        return super.onKeyDown(code, event);
    }

    @Override public boolean onKeyUp(int code, KeyEvent event) {
        if (event.getAction() == KeyEvent.ACTION_UP && event.getKeyCode() == code) {
            label.setText(getString(R.string.released, code, taps));
            return true;
        }
        return super.onKeyUp(code, event);
    }
}
