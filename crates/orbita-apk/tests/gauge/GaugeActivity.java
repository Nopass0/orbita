package dev.orbita.gauge;

import android.app.Activity;
import android.os.Bundle;
import android.view.View;
import android.widget.ProgressBar;
import android.widget.TextView;

/** A local example of a tall column, a horizontal meter and a native button. */
public final class GaugeActivity extends Activity implements View.OnClickListener {
    @Override protected void onCreate(Bundle saved) {
        super.onCreate(saved);
        setContentView(R.layout.column);
        findViewById(R.id.finish).setOnClickListener(this);
    }

    @Override public void onClick(View view) {
        ProgressBar progress = findViewById(R.id.progress);
        TextView total = findViewById(R.id.total);
        progress.setProgress(1000);
        total.setText("100%");
    }
}
