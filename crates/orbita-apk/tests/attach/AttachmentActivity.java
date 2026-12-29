package dev.orbita.attach;

import android.app.Activity;
import android.content.Intent;
import android.database.Cursor;
import android.net.Uri;
import android.os.Bundle;
import android.provider.OpenableColumns;
import android.view.View;
import android.widget.TextView;
import java.io.IOException;
import java.io.InputStream;

/** The app only sees a content URI for the selected file, never a path. */
public final class AttachmentActivity extends Activity implements View.OnClickListener {
    private TextView status;
    private TextView prefix;
    private TextView filename;

    @Override protected void onCreate(Bundle state) {
        super.onCreate(state);
        setContentView(R.layout.main);
        status = (TextView) findViewById(R.id.status);
        prefix = (TextView) findViewById(R.id.prefix);
        filename = (TextView) findViewById(R.id.filename);
        findViewById(R.id.photo).setOnClickListener(this);
        findViewById(R.id.video).setOnClickListener(this);
        findViewById(R.id.document).setOnClickListener(this);
    }

    @Override public void onClick(View button) {
        if (button.getId() == R.id.document) {
            // A single URI is a valid result even when the provider permits more.
            Intent document = new Intent(Intent.ACTION_GET_CONTENT)
                    .addCategory(Intent.CATEGORY_OPENABLE)
                    .setType("*/*")
                    .putExtra("android.intent.extra.ALLOW_MULTIPLE", true)
                    .putExtra("android.content.extra.SHOW_ADVANCED", true);
            startActivityForResult(document, 105);
            return;
        }
        boolean image = button.getId() == R.id.photo;
        Intent request = new Intent(Intent.ACTION_GET_CONTENT);
        request.setType(image ? "image/*" : "video/*");
        request.addCategory(Intent.CATEGORY_OPENABLE);
        startActivityForResult(request, image ? 51 : 52);
    }

    @Override protected void onActivityResult(int code, int result, Intent data) {
        filename.setText("");
        if (result != RESULT_OK || (code != 51 && code != 52 && code != 105)
                || data == null || data.getData() == null) {
            status.setText(R.string.cancel);
            prefix.setText("");
            return;
        }
        Uri selection = data.getData();
        String name = "";
        String mime = getContentResolver().getType(selection);
        int declared = -1;
        if (code == 105) {
            status.setText(R.string.unavailable);
            prefix.setText("");
            String[] columns = { OpenableColumns.DISPLAY_NAME, OpenableColumns.SIZE, "mime_type" };
            Cursor row = getContentResolver().query(selection, columns, null, null, null);
            if (row == null) return;
            if (!row.moveToFirst()) {
                row.close();
                return;
            }
            name = row.getString(0).trim();
            declared = row.getInt(1);
            String type = row.getString(2).trim();
            row.close();
            if (!type.equals(mime)) return;
        }
        try {
            InputStream reader = getContentResolver().openInputStream(selection);
            int size = reader.available();
            int a = reader.read();
            int b = reader.read();
            int c = reader.read();
            int d = reader.read();
            reader.close();
            if (code == 105 && size != declared) return;
            filename.setText(name);
            status.setText(getString(R.string.size, mime, size));
            prefix.setText(getString(R.string.prefix, a, b, c, d));
        } catch (IOException failure) {
            return;
        }
    }
}
