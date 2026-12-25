package dev.orbita.levels;

import android.app.Activity;
import android.os.Bundle;
import android.view.View;
import android.widget.ProgressBar;
import android.widget.SeekBar;
import android.widget.TextView;

public final class LevelsActivity extends Activity
        implements SeekBar.OnSeekBarChangeListener, View.OnClickListener {
    private SeekBar level;
    private ProgressBar indicator;
    private TextView status, value, source;

    @Override public void onCreate(Bundle state) {
        super.onCreate(state);
        setContentView(R.layout.main);
        level = (SeekBar)findViewById(R.id.level);
        indicator = (ProgressBar)findViewById(R.id.indicator);
        value = (TextView)findViewById(R.id.value);
        status = (TextView)findViewById(R.id.status);
        source = (TextView)findViewById(R.id.source);
        level.setOnSeekBarChangeListener(this);
        level.setProgress(24);
        findViewById(R.id.reset).setOnClickListener(this);
        findViewById(R.id.limit).setOnClickListener(this);
    }

    @Override public void onProgressChanged(SeekBar bar, int progress, boolean fromUser) {
        value.setText(Integer.toString(progress));
        source.setText(fromUser ? R.string.touch : R.string.program);
        indicator.setProgress(bar.getProgress());
    }

    @Override public void onStartTrackingTouch(SeekBar bar) {
        status.setText(R.string.dragging);
    }

    @Override public void onStopTrackingTouch(SeekBar bar) {
        status.setText(R.string.stopped);
    }

    @Override public void onClick(View view) {
        if (view.getId() == R.id.reset) {
            level.setMax(indicator.getMax());
            level.setProgress(24);
        } else {
            level.setMax(10);
        }
    }
}
