package dev.orbita.detached;

import android.app.Activity;
import android.os.Bundle;
import android.view.View;
import android.widget.Button;

/** Inflate two distinct copies. Equal IDs must resolve within the requested tree. */
public final class DetachedActivity extends Activity {
    @Override protected void onCreate(Bundle state) {
        super.onCreate(state);
        setContentView(R.layout.panel);
        View copy = getLayoutInflater().inflate(R.layout.panel, null, false);
        Button fresh = (Button) copy.findViewById(R.id.label);
        fresh.setText("New tree");
        Button old = (Button) findViewById(R.id.label);
        old.setText("Previous tree");
        setContentView(copy);
    }

    public void change(View view) {
        ((Button) view).setText("Pressed");
    }
}
