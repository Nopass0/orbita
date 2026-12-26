package dev.orbita.envelope;

import android.app.Activity;
import android.content.Intent;
import android.os.Bundle;
import android.view.View;
import android.widget.Button;
import android.widget.EditText;
import android.widget.LinearLayout;
import android.widget.TextView;

/** A plain-text note and its display options travel together. */
public final class EnvelopeActivity extends Activity implements View.OnClickListener {
    private EditText note;

    @Override protected void onCreate(Bundle saved) {
        super.onCreate(saved);
        LinearLayout column = new LinearLayout(this);
        column.setOrientation(LinearLayout.VERTICAL);
        TextView label = new TextView(this);
        label.setText("New note");
        note = new EditText(this);
        note.setText("Across the window");
        Button send = new Button(this);
        send.setText("Preview");
        send.setOnClickListener(this);
        column.addView(label);
        column.addView(note);
        column.addView(send);
        setContentView(column);
    }

    @Override public void onClick(View view) {
        String line = note.getText().toString();
        Bundle original = new Bundle(4);
        original.putString("subject", "Note");
        original.putCharSequence(Intent.EXTRA_TEXT, line);
        original.putInt("length", line.codePointCount(0, line.length()));
        original.putBoolean("empty", line.isEmpty());
        Bundle values = new Bundle(original);
        original.clear();
        Intent intent = new Intent(this, NoteActivity.class);
        intent.putExtra("temporary", true);
        intent.putExtras(values);
        intent.removeExtra("temporary");
        values.remove(Intent.EXTRA_TEXT);
        startActivity(intent);
    }
}
