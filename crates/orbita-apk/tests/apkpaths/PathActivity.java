package dev.orbita.apkpaths;

import android.app.Activity;
import android.content.SharedPreferences;
import android.os.Bundle;
import android.view.View;
import android.widget.TextView;
import java.io.File;
import java.io.FileInputStream;
import java.io.FileOutputStream;
import java.io.IOException;

/** Write only on an explicit tap. Compare the saved bytes again after reopening. */
public final class PathActivity extends Activity {
    private TextView status;

    @Override protected void onCreate(Bundle state) {
        super.onCreate(state);
        setContentView(R.layout.home);
        status = (TextView) findViewById(R.id.status);
        refresh(0);
    }

    public void save(View button) { refresh(1); }
    public void clear(View button) { refresh(2); }

    private void refresh(int action) {
        status.setText("Unavailable");
        SharedPreferences proof = getSharedPreferences("startup", MODE_PRIVATE);
        String source = proof.getString("apk", "");
        String dir = proof.getString("directory", "");
        if (!proof.getBoolean("readable", false) || !source.equals(getPackageCodePath())
                || !dir.equals(proof.getString("root", ""))
                || !dir.equals(getFilesDir().getAbsolutePath())) return;
        File apk = new File(source);
        if (!apk.isFile() || apk.canWrite()) return;
        File saved = new File(dir, "header.bin");
        if (action == 1 && !copy(source, saved)) return;
        if (action == 2 && !saved.delete()) return;
        if (!saved.exists()) status.setText("Ready");
        else if (saved.length() == 4 && valid(saved)) status.setText("Header verified");
    }

    private boolean copy(String source, File saved) {
        byte[] bytes = new byte[4];
        try {
            FileInputStream input = new FileInputStream(source);
            int count = input.read(bytes);
            input.close();
            FileOutputStream output = new FileOutputStream(saved);
            output.write(bytes, 0, count);
            output.close();
            return count == 4;
        } catch (IOException failure) {
            return false;
        }
    }

    private boolean valid(File file) {
        byte[] bytes = new byte[4];
        try {
            FileInputStream input = new FileInputStream(file);
            int count = input.read(bytes);
            input.close();
            int header = (bytes[0] & 255) | ((bytes[1] & 255) << 8)
                    | ((bytes[2] & 255) << 16) | (bytes[3] << 24);
            return count == 4 && header == 0x04034b50;
        } catch (IOException failure) {
            return false;
        }
    }
}
