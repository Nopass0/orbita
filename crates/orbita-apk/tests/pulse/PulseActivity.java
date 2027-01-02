package dev.orbita.pulse;

import android.app.Activity;
import android.os.Bundle;
import android.widget.Button;
import android.widget.TextView;

/** Two owner-only captures route to separate private synthetic methods. */
public final class PulseActivity extends Activity {
    private boolean frozen;
    private int count;
    private Button toggle;
    private TextView title;

    @Override protected void onCreate(Bundle state) {
        super.onCreate(state);
        setContentView(R.layout.main);
        title = (TextView) findViewById(R.id.counter);
        toggle = (Button) findViewById(R.id.toggle);
        Button step = (Button) findViewById(R.id.step);
        toggle.setOnClickListener(v -> {
            frozen = !frozen;
            toggle.setText(frozen ? "Resume" : "Hold");
        });
        step.setOnClickListener(v -> {
            if (!frozen) {
                count++;
                title.setText("Ticks " + count);
            }
        });
    }
}
