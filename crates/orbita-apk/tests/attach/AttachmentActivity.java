package dev.orbita.attach;

import android.app.Activity;
import android.content.Intent;
import android.net.Uri;
import android.os.Bundle;
import android.view.View;
import android.widget.TextView;
import java.io.IOException;
import java.io.InputStream;

/** The app only sees a content URI for the selected file, never a path. */
public final class AttachmentActivity extends Activity implements View.OnClickListener {
    private TextView status;
    private TextView prefix;

    @Override protected void onCreate(Bundle state) {
        super.onCreate(state);
        setContentView(R.layout.main);
        status = (TextView) findViewById(R.id.status);
        prefix = (TextView) findViewById(R.id.prefix);
        findViewById(R.id.photo).setOnClickListener(this);
        findViewById(R.id.video).setOnClickListener(this);
    }

    @Override public void onClick(View button) {
        boolean image = button.getId() == R.id.photo;
        Intent request = new Intent(Intent.ACTION_GET_CONTENT);
        request.setType(image ? "image/*" : "video/*");
        request.addCategory(Intent.CATEGORY_OPENABLE);
        startActivityForResult(request, image ? 51 : 52);
    }

    @Override protected void onActivityResult(int code, int result, Intent data) {
        if (result != RESULT_OK || (code != 51 && code != 52)) {
            status.setText(R.string.cancel);
            prefix.setText("");
            return;
        }
        Uri selection = data.getData();
        try {
            InputStream reader = getContentResolver().openInputStream(selection);
            int size = reader.available();
            int a = reader.read();
            int b = reader.read();
            int c = reader.read();
            int d = reader.read();
            reader.close();
            status.setText(getString(R.string.size, getContentResolver().getType(selection), size));
            prefix.setText(getString(R.string.prefix, a, b, c, d));
        } catch (IOException failure) {
            return;
        }
    }
}
