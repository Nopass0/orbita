package dev.orbita.selfapk;

import android.app.Activity;
import android.content.SharedPreferences;
import android.os.Bundle;
import android.view.View;
import android.widget.Button;
import android.widget.LinearLayout;
import android.widget.TextView;
import java.io.File;
import java.io.FileInputStream;
import java.io.IOException;

/** Read the local ZIP header through two independent Android API paths. */
public final class SelfApkActivity extends Activity implements View.OnClickListener {
    private TextView result;
    private int bytes;
    private int signature;
    private int first;
    private int count;

    @Override protected void onCreate(Bundle saved) {
        super.onCreate(saved);
        LinearLayout column = new LinearLayout(this);
        column.setOrientation(LinearLayout.VERTICAL);
        result = new TextView(this);
        Button button = new Button(this);
        button.setText("Read and save");
        button.setOnClickListener(this);
        column.addView(result);
        column.addView(button);
        setContentView(column);
        refresh(0);
    }

    @Override public void onClick(View button) {
        refresh(1);
    }

    private void refresh(int save) {
        result.setText("Unavailable");
        String path = getPackageCodePath();
        String source = getApplicationInfo().sourceDir;
        if (path == null || !path.equals(source)) return;
        File file = new File(path);
        if (!file.isFile() || !file.canRead() || file.canWrite()) return;
        if (!read(path, source) || bytes != file.length() || count != 4
                || first != 'P' || signature != 0x04034b50) return;
        SharedPreferences proof = getSharedPreferences("proof", MODE_PRIVATE);
        int reads = proof.getInt("reads", 0);
        if (save != 0) {
            reads++;
            proof.edit().putInt("bytes", bytes).putInt("header", signature)
                    .putInt("reads", reads).apply();
        }
        result.setText("Read " + reads + " APK " + bytes);
    }

    private boolean read(String path, String source) {
        File file = new File(path);
        byte[] header = new byte[4];
        try {
            FileInputStream input = new FileInputStream(file);
            bytes = input.available();
            count = input.read(header);
            input.close();
            FileInputStream second = new FileInputStream(source);
            first = second.read();
            second.close();
            signature = header[0] | (header[1] << 8) | (header[2] << 16) | (header[3] << 24);
            return true;
        } catch (IOException failure) {
            return false;
        }
    }
}
