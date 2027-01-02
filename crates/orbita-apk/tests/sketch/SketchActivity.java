package dev.orbita.sketch;

import android.app.Activity;
import android.os.Bundle;
import android.view.View;
import android.widget.Button;
import android.widget.LinearLayout;
import android.widget.TextView;

/** Deterministic sample values. No hardware, files, network or permissions. */
public final class SketchActivity extends Activity implements View.OnClickListener {
    private TraceView trace;
    private Button sample;
    private Button clear;
    private TextView status;
    private int phase;

    @Override protected void onCreate(Bundle saved) {
        super.onCreate(saved);
        LinearLayout root = new LinearLayout(this);
        root.setOrientation(LinearLayout.VERTICAL);
        root.setBackgroundColor(0xff101c2a);
        TextView heading = new TextView(this);
        heading.setText("Waveform");
        heading.setTextColor(0xffeff6fc);
        heading.setTextSize(26f);
        root.addView(heading);

        status = new TextView(this);
        status.setText("Tap Sample to add a point");
        status.setTextColor(0xffadbfce);
        status.setTextSize(15f);
        root.addView(status);
        float density = getResources().getDisplayMetrics().density;
        trace = new TraceView(this);
        LinearLayout.LayoutParams params =
            new LinearLayout.LayoutParams(-1, Math.round(150 * density));
        params.topMargin = Math.round(12 * density);
        root.addView(trace, params);
        trace.add(21f);
        trace.add(64f);
        trace.add(48f);
        trace.add(78f);
        trace.add(54f);

        sample = new Button(this);
        sample.setText("Sample");
        sample.setOnClickListener(this);
        root.addView(sample);
        clear = new Button(this);
        clear.setText("Clear");
        clear.setOnClickListener(this);
        root.addView(clear);
        Button info = new Button(this);
        info.setText("About");
        info.setOnClickListener(this);
        root.addView(info);
        setContentView(root);
    }

    @Override public void onClick(View view) {
        if (view == sample) {
            phase = (phase + 37) % 80;
            trace.add(phase + 10f);
            status.setText("Added one sample");
        } else if (view == clear) {
            trace.clear();
            status.setText("Tap Sample to start over");
        } else {
            status.setText("Sketch keeps 120 samples in memory");
        }
    }
}
