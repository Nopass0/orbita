package dev.orbita.jot;

import android.app.Activity;
import android.content.Intent;
import android.os.Bundle;
import android.view.View;
import android.widget.TextView;

/** A second, non-exported Activity. Saving is always a separate user action. */
public final class PreviewActivity extends Activity implements View.OnClickListener {
    @Override
    protected void onCreate(Bundle state) {
        super.onCreate(state);
        setTitle(R.string.preview);
        setContentView(R.layout.preview);
        Intent intent = getIntent();
        TextView line = (TextView) findViewById(R.id.line);
        if (intent.getBooleanExtra("empty", true)) {
            line.setText(R.string.empty);
        } else {
            line.setText(intent.getStringExtra("line"));
        }
        TextView count = (TextView) findViewById(R.id.length);
        count.setText(getString(R.string.count, intent.getIntExtra("length", 0)));
        findViewById(R.id.save).setOnClickListener(this);
        findViewById(R.id.back).setOnClickListener(this);
    }

    @Override
    public void onClick(View view) {
        if (view.getId() == R.id.save) {
            String text = getIntent().getStringExtra("line");
            getSharedPreferences("notes", MODE_PRIVATE).edit().putString("saved", text).apply();
        }
        finish();
    }
}
