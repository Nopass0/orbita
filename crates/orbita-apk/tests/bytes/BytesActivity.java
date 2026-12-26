package dev.orbita.bytes;

import android.app.Activity;
import android.os.Bundle;
import android.view.View;
import android.widget.Button;
import android.widget.LinearLayout;
import android.widget.TextView;

import java.io.FileInputStream;
import java.io.FileOutputStream;
import java.io.IOException;
import java.nio.charset.StandardCharsets;

/** The label is read from the stored file, never assigned the input literal. */
public final class BytesActivity extends Activity implements View.OnClickListener {
    private String message;
    private TextView label;

    @Override protected void onCreate(Bundle saved) {
        super.onCreate(saved);
        LinearLayout column = new LinearLayout(this);
        column.setOrientation(LinearLayout.VERTICAL);
        TextView title = new TextView(this);
        title.setText("UTF-8 • note.txt");
        label = new TextView(this);
        label.setText(load() ? message : "Empty");
        Button button = new Button(this);
        button.setOnClickListener(this);
        button.setText("Save note");
        column.addView(title);
        column.addView(label);
        column.addView(button);
        setContentView(column);
    }

    @Override public void onClick(View button) {
        if (save() && load()) label.setText(message);
        else label.setText("Could not save");
    }

    private boolean save() {
        byte[] bytes = "Привет, orbita".getBytes(StandardCharsets.UTF_8);
        bytes[bytes.length - 6] = (byte) (bytes[bytes.length - 6] - 32);
        try {
            FileOutputStream out = openFileOutput("note.txt", MODE_PRIVATE);
            out.write(bytes, 0, bytes.length - 1);
            out.write("a!".getBytes());
            out.close();
            return true;
        } catch (IOException failure) {
            return false;
        }
    }

    private boolean load() {
        try {
            FileInputStream in = openFileInput("note.txt");
            byte[] bytes = new byte[64];
            int count = in.read(bytes, 1, bytes.length - 1);
            in.close();
            message = new String(bytes, 1, count, StandardCharsets.UTF_8);
            return true;
        } catch (IOException failure) {
            return false;
        }
    }
}
