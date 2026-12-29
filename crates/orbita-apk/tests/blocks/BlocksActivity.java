package dev.orbita.blocks;

import android.app.Activity;
import android.content.Intent;
import android.content.res.AssetFileDescriptor;
import android.os.Bundle;
import android.view.View;
import android.widget.TextView;
import java.io.File;
import java.io.FileInputStream;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.nio.charset.StandardCharsets;

/** Compare file block counts. Save a report only after a separate tap. */
public final class BlocksActivity extends Activity implements View.OnClickListener {
    private final BlockPlan pages = new BlockPlan();
    private final BlockPlan chunks = new BlockPlan(null);
    private TextView size;
    private TextView time;
    private String report;

    @Override protected void onCreate(Bundle state) {
        super.onCreate(state);
        setContentView(R.layout.main);
        size = (TextView) findViewById(R.id.size);
        time = (TextView) findViewById(R.id.time);
        findViewById(R.id.choose).setOnClickListener(this);
        findViewById(R.id.save).setOnClickListener(this);
        for (String name : fileList()) {
            if ("blocks.txt".equals(name)) {
                File saved = getFileStreamPath(name);
                if (saved.isFile() && saved.canRead()) time.setText(R.string.saved);
                break;
            }
        }
    }

    @Override public void onClick(View button) {
        if (button.getId() == R.id.choose) {
            Intent request = new Intent(Intent.ACTION_GET_CONTENT);
            request.setType("image/png");
            request.addCategory(Intent.CATEGORY_OPENABLE);
            startActivityForResult(request, 71);
        } else if (report != null) {
            time.setText(save() ? R.string.saved : R.string.failed);
        }
    }

    @Override protected void onActivityResult(int code, int result, Intent data) {
        report = null;
        time.setText("");
        if (code != 71 || result != RESULT_OK) {
            size.setText(R.string.cancel);
            return;
        }
        size.setText(R.string.unavailable);
        try {
            AssetFileDescriptor asset =
                    getContentResolver().openAssetFileDescriptor(data.getData(), "r");
            if (asset == null) return;
            long length = asset.getLength();
            FileInputStream file = asset.createInputStream();
            InputStream stream = file;
            boolean png = file.read() == 137 && stream.read() == 80
                    && stream.read() == 78 && stream.read() == 71
                    && stream.read() == 13 && stream.read() == 10
                    && stream.read() == 26 && stream.read() == 10
                    // The first chunk must be a 13-byte IHDR.
                    && stream.read() == 0 && stream.read() == 0
                    && stream.read() == 0 && stream.read() == 13
                    && stream.read() == 'I' && stream.read() == 'H'
                    && stream.read() == 'D' && stream.read() == 'R';
            file.close();
            asset.close();
            if (png && length >= 33) show(length);
        } catch (IOException failure) {
            return;
        }
    }

    private void show(long length) {
        if (length < 0 || length > 2147483647L) return;
        int bytes = (int) length;
        int small = pages.blocks(bytes);
        int large = chunks.blocks(bytes);
        size.setText(small + " blocks of 4 KiB");
        time.setText(large + " blocks of 64 KiB");
        report = bytes + " bytes\n4 KiB: " + small + "\n64 KiB: " + large + "\n";
    }

    private boolean save() {
        byte[] bytes = report.getBytes(StandardCharsets.UTF_8);
        File file = getFileStreamPath("blocks.txt");
        if (file.exists() && !file.canWrite()) return false;
        File staged = new File(getCacheDir(), ".blocks.txt.tmp");
        try {
            FileOutputStream out = new FileOutputStream(staged);
            out.write(bytes);
            out.close();
        } catch (IOException failure) {
            return false;
        }
        if (staged.length() != bytes.length || !staged.renameTo(file)) {
            staged.delete();
            return false;
        }
        return file.canRead() && file.length() == bytes.length;
    }
}
