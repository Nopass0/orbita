package dev.orbita.survey;

import android.app.Activity;
import android.os.Bundle;
import android.view.View;
import android.widget.RadioGroup;
import android.widget.CompoundButton;
import android.widget.ToggleButton;
import android.widget.TextView;

public final class SurveyActivity extends Activity implements RadioGroup.OnCheckedChangeListener,
        CompoundButton.OnCheckedChangeListener, View.OnClickListener {
    private RadioGroup group;
    private ToggleButton lock;
    private TextView summary;
    private int changes;

    @Override public void onCreate(Bundle state) {
        super.onCreate(state);
        setContentView(R.layout.main);
        group = (RadioGroup)findViewById(R.id.group);
        lock = (ToggleButton)findViewById(R.id.lock);
        summary = (TextView)findViewById(R.id.summary);
        group.setOnCheckedChangeListener(this);
        lock.setOnCheckedChangeListener(this);
        findViewById(R.id.clear).setOnClickListener(this);
        findViewById(R.id.reset).setOnClickListener(this);
        refresh();
    }

    private void refresh() {
        int id = group.getCheckedRadioButtonId();
        summary.setText(id == R.id.am ? R.string.am : id == R.id.pm ? R.string.pm : R.string.empty);
        ((TextView)findViewById(R.id.count)).setText(Integer.toString(changes));
    }

    @Override public void onCheckedChanged(RadioGroup view, int id) {
        changes++;
        refresh();
    }

    @Override public void onCheckedChanged(CompoundButton view, boolean checked) {
        findViewById(R.id.clear).setEnabled(!checked);
    }

    @Override public void onClick(View view) {
        if (view.getId() == R.id.clear) {
            group.clearCheck();
        } else {
            group.check(R.id.am);
            lock.setChecked(false);
        }
    }
}
