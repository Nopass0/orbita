package dev.orbita.opentext;

import android.app.Activity;
import android.content.Intent;
import android.os.Bundle;
import android.view.View;
import android.widget.TextView;
import java.io.ByteArrayOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.nio.charset.StandardCharsets;

/** Read only the user's selection during onActivityResult. */
public final class OpenTextActivity extends Activity {
    private TextView status;

    @Override protected void onCreate(Bundle state) {
        super.onCreate(state);
        setContentView(R.layout.home);
        status = (TextView) findViewById(R.id.status);
        status.setText("Select a document");
    }

    public void open(View button) {
        Intent request = new Intent("android.intent.action.OPEN_DOCUMENT");
        request.addCategory(Intent.CATEGORY_OPENABLE);
        request.setType("text/*");
        startActivityForResult(request, 1);
    }

    @Override protected void onActivityResult(int code, int result, Intent data) {
        if (code != 1 || result != RESULT_OK || data == null) {
            status.setText("Cancelled");
            return;
        }
        try {
            InputStream input = getContentResolver().openInputStream(data.getData());
            byte[] buffer = new byte[8];
            ByteArrayOutputStream output = new ByteArrayOutputStream();
            int count;
            while ((count = input.read(buffer)) != -1) {
                output.write(buffer, 0, count);
            }
            input.close();
            status.setText(new String(output.toByteArray(), StandardCharsets.UTF_8));
        } catch (IOException failure) {
            return;
        }
    }
}
