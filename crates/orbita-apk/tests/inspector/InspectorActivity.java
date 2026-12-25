package dev.orbita.inspector;

import android.app.Activity;
import android.net.Uri;
import android.os.Bundle;
import android.view.DragEvent;
import android.view.View;
import android.widget.TextView;
import java.io.IOException;
import java.io.InputStream;

/** Uses only the content URI in this confirmed DragEvent. No filesystem permissions. */
public final class InspectorActivity extends Activity implements View.OnDragListener {
    private TextView target;
    private TextView mime;
    private TextView state;

    @Override
    protected void onCreate(Bundle saved) {
        super.onCreate(saved);
        setContentView(R.layout.main);
        target = (TextView) findViewById(R.id.target);
        mime = (TextView) findViewById(R.id.mime);
        state = (TextView) findViewById(R.id.state);
        target.setOnDragListener(this);
    }

    @Override
    public boolean onDrag(View view, DragEvent event) {
        int action = event.getAction();
        if (action == DragEvent.ACTION_DRAG_STARTED) {
            return event.getClipDescription().hasMimeType("*/*");
        }
        if (action == DragEvent.ACTION_DROP) {
            Uri uri = event.getClipData().getItemAt(0).getUri();
            if (!"content".equals(uri.getScheme())) return false;
            try {
                InputStream file = getContentResolver().openInputStream(uri);
                if (file == null) return false;
                int remaining = file.available();
                int a = file.read();
                int b = file.read();
                int c = file.read();
                int d = file.read();
                file.close();
                String label = "Other prefix";
                if (a < 0) label = "Empty file";
                if (a == 137 && b == 80 && c == 78 && d == 71) label = "PNG prefix";
                if (a == 255 && b == 216 && c == 255) label = "JPEG prefix";
                if (a == 37 && b == 80 && c == 68 && d == 70) label = "PDF prefix";
                state.setText(label);
                target.setText(Integer.toString(remaining));
                mime.setText(getContentResolver().getType(uri));
                return true;
            } catch (IOException failure) {
                return false;
            }
        }
        return true;
    }
}
