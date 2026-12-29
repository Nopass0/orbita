package dev.orbita.pnginfo;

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
import java.nio.charset.StandardCharsets;

/** Inspect the PNG header without decoding image pixels. Save a report only after a separate tap. */
public final class PngInfoActivity extends Activity implements View.OnClickListener {
    private final ColorSet rgb = new ColorSet(2, 6);
    private final ColorSet alpha = new ColorSet(2, 4, 6);
    private TextView color;
    private TextView channel;
    private String report;

    @Override protected void onCreate(Bundle state) {
        super.onCreate(state);
        setContentView(R.layout.main);
        color = (TextView) findViewById(R.id.color);
        channel = (TextView) findViewById(R.id.channel);
        findViewById(R.id.choose).setOnClickListener(this);
        findViewById(R.id.save).setOnClickListener(this);
        File[] entries = getFilesDir().listFiles();
        if (entries == null) return;
        for (File saved : entries) {
            if (!saved.isHidden() && saved.isFile() && saved.canRead()
                    && "png-info.txt".equals(saved.getName())) {
                channel.setText(R.string.saved);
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
            channel.setText(save() ? R.string.saved : R.string.failed);
        }
    }

    @Override protected void onActivityResult(int code, int result, Intent data) {
        report = null;
        channel.setText("");
        if (code != 71 || result != RESULT_OK) {
            color.setText(R.string.cancel);
            return;
        }
        color.setText(R.string.unavailable);
        try {
            AssetFileDescriptor asset =
                    getContentResolver().openAssetFileDescriptor(data.getData(), "r");
            if (asset == null) return;
            long length = asset.getLength();
            FileInputStream file = asset.createInputStream();
            byte[] header = new byte[26];
            int count = file.read(header);
            file.close();
            asset.close();
            if (length >= 33 && count == header.length
                    && header[0] == -119 && header[1] == 'P'
                    && header[2] == 'N' && header[3] == 'G'
                    && header[4] == 13 && header[5] == 10
                    && header[6] == 26 && header[7] == 10
                    && header[8] == 0 && header[9] == 0
                    && header[10] == 0 && header[11] == 13
                    && header[12] == 'I' && header[13] == 'H'
                    && header[14] == 'D' && header[15] == 'R') {
                show(header[24], header[25]);
            }
        } catch (IOException failure) {
            return;
        }
    }

    private void show(int depth, int type) {
        // Indexed and grayscale samples may have fewer than eight bits.
        if (depth != 8 && !(depth == 16 && type != 3)
                && !((type == 0 || type == 3) && (depth == 1 || depth == 2 || depth == 4))) return;
        String mode;
        if (rgb.contains(type)) mode = "RGB";
        else if (type == 0 || type == 4) mode = "Grayscale";
        else if (type == 3) mode = "Indexed";
        else return;
        String transparency = alpha.contains(type) ? "Alpha channel" : "No alpha channel";
        color.setText(mode + ", " + depth + " bit");
        channel.setText(transparency);
        report = mode + "\nDepth " + depth + "\nType " + type + "\n" + transparency + "\n";
    }

    private boolean save() {
        byte[] bytes = report.getBytes(StandardCharsets.UTF_8);
        File file = getFileStreamPath("png-info.txt");
        if (file.exists() && !file.canWrite()) return false;
        File staged = new File(getCacheDir(), ".png-info.txt.tmp");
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
