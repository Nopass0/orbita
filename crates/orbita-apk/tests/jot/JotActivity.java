package dev.orbita.jot;

import android.app.Activity;
import android.content.Intent;
import android.os.Bundle;
import android.view.View;
import android.widget.EditText;

/** Edit a single local note. The last saved version can be recalled explicitly. */
public final class JotActivity extends Activity implements View.OnClickListener {
    private EditText entry;

    @Override
    protected void onCreate(Bundle state) {
        super.onCreate(state);
        setContentView(R.layout.main);
        entry = (EditText) findViewById(R.id.entry);
        findViewById(R.id.recall).setOnClickListener(this);
        findViewById(R.id.preview).setOnClickListener(this);
        recall();
    }

    private void recall() {
        entry.setText(getSharedPreferences("notes", MODE_PRIVATE).getString("saved", ""));
    }

    @Override
    public void onClick(View view) {
        if (view.getId() == R.id.recall) {
            recall();
            return;
        }
        String text = entry.getText().toString();
        int count = text.codePointCount(0, text.length());
        Intent preview = new Intent(this, PreviewActivity.class)
                .putExtra("line", text)
                .putExtra("length", count)
                .putExtra("empty", text.isEmpty());
        startActivity(preview);
    }
}
