package dev.orbita.frame;

import android.app.Activity;
import android.os.Bundle;
import android.view.View;
import android.widget.Button;

/** Two fully overlapping buttons. Only the uppermost visible one responds. */
public final class FrameActivity extends Activity {
    private Button top;
    private Button bottom;

    @Override protected void onCreate(Bundle state) {
        super.onCreate(state);
        setContentView(R.layout.main);
        top = (Button) findViewById(R.id.top);
        bottom = (Button) findViewById(R.id.bottom);
    }

    public void hide(View button) {
        top.setVisibility(View.INVISIBLE);
        bottom.setText("Show top");
    }

    public void show(View button) {
        if (top.getVisibility() == View.INVISIBLE) {
            top.setVisibility(View.VISIBLE);
            bottom.setText("Bottom");
        }
    }
}
