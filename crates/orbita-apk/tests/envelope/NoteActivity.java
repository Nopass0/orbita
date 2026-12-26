package dev.orbita.envelope;

import android.app.Activity;
import android.content.Intent;
import android.os.Bundle;
import android.view.View;
import android.widget.Button;
import android.widget.LinearLayout;
import android.widget.TextView;

/** Reading or mutating this copy cannot modify the original intent. */
public final class NoteActivity extends Activity implements View.OnClickListener {
    @Override protected void onCreate(Bundle saved) {
        super.onCreate(saved);
        Intent intent = getIntent();
        Bundle copy = intent.getExtras();
        LinearLayout column = new LinearLayout(this);
        column.setOrientation(LinearLayout.VERTICAL);
        TextView title = new TextView(this);
        title.setText(copy.getString("subject", "Missing") + " · " + copy.getInt("length", -1));
        TextView line = new TextView(this);
        if (copy.containsKey("temporary") || copy.size() != 4) {
            line.setText("Invalid extras");
        } else if (copy.getBoolean("empty")) {
            line.setText("Empty note");
        } else {
            copy.clear();
            line.setText(intent.getCharSequenceExtra(Intent.EXTRA_TEXT));
        }
        Button back = new Button(this);
        back.setText("Edit");
        back.setOnClickListener(this);
        column.addView(title);
        column.addView(line);
        column.addView(back);
        setContentView(column);
    }

    @Override public void onClick(View view) {
        finish();
    }
}
