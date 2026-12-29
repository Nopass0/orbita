package dev.orbita.measure;

import android.app.Activity;
import android.content.Intent;
import android.content.res.AssetFileDescriptor;
import android.os.Bundle;
import android.view.View;
import android.widget.TextView;
import java.io.File;
import java.io.FileOutputStream;
import java.io.IOException;
import java.nio.charset.StandardCharsets;

/** Measure one selected file. A separate gesture saves only the two numbers. */
public final class MeasureActivity extends Activity implements View.OnClickListener {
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

    // Keep microsecond precision before rounding up to a whole millisecond.
    private static long millis(long bytes, int bitsPerSecond) {
        long micros = bytes * 8000000L / bitsPerSecond;
        return (micros + 999L) / 1000L;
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
            asset.close();
            show(length);
        } catch (IOException failure) {
            return;
        }
    }

    private void show(long length) {
        if (length < 0) return;
        String count = Long.toString(length);
        String delay = String.valueOf(millis(length, 128000));
        size.setText(count + " bytes");
        time.setText(delay + " ms at 128 kb/s");
        report = count + " bytes\n" + delay + " ms at 128 kb/s\n";
    }

    private boolean save() {
        byte[] bytes = report.getBytes(StandardCharsets.UTF_8);
        File file = getFileStreamPath("size.txt");
        try {
            FileOutputStream out = new FileOutputStream(file);
            out.write(bytes);
            out.close();
        } catch (IOException failure) {
            return false;
        }
        return file.length() == bytes.length;
    }
}
