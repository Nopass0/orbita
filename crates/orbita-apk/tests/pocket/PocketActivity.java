package dev.orbita.pocket;

import android.app.Activity;
import android.os.Bundle;
import android.view.View;
import android.widget.Button;
import android.widget.LinearLayout;
import android.widget.TextView;

import java.io.File;
import java.io.FileInputStream;
import java.io.FileOutputStream;
import java.io.IOException;

/** One private byte. The number is read back from a fresh stream after saving. */
public final class PocketActivity extends Activity implements View.OnClickListener {
    private TextView label;
    private int value;

    @Override protected void onCreate(Bundle saved) {
        super.onCreate(saved);
        LinearLayout column = new LinearLayout(this);
        column.setOrientation(LinearLayout.VERTICAL);
        TextView title = new TextView(this);
        title.setText("Private files");
        label = new TextView(this);
        Button button = new Button(this);
        button.setOnClickListener(this);
        button.setText("Save next number");
        column.addView(title);
        column.addView(label);
        column.addView(button);
        setContentView(column);
        refresh();
    }

    @Override public void onClick(View button) {
        if (save()) refresh();
        else label.setText("Write failed");
    }

    private boolean save() {
        String owner = getApplicationInfo().dataDir;
        if (!owner.equals(getDataDir().getAbsolutePath())
                || !owner.equals(getFilesDir().getParent())
                || !owner.equals(getCacheDir().getParentFile().getPath())) return false;
        File dir = new File(owner, "files/settings");
        if (!dir.isDirectory() && !dir.mkdirs()) return false;
        File file = new File(dir, "counter.bin");
        try {
            FileOutputStream out = new FileOutputStream(file);
            out.write(value + 1);
            out.close();
            return true;
        } catch (IOException failure) {
            return false;
        }
    }

    private boolean read() {
        File file = new File(getDataDir(), "files/settings/counter.bin");
        if (!file.isFile()) return false;
        try {
            FileInputStream in = new FileInputStream(file);
            value = in.read();
            in.close();
            return true;
        } catch (IOException failure) {
            return false;
        }
    }

    private void refresh() {
        if (read()) label.setText("counter.bin  " + value);
        else label.setText("No saved file");
    }
}
