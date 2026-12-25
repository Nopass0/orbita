package dev.orbita.reader;

import android.app.Activity;
import android.content.ClipData;
import android.net.Uri;
import android.os.Bundle;
import android.view.DragEvent;
import android.view.View;
import android.widget.TextView;

/** Receives one plain-text content URI via the registered Android listener. */
public final class ReaderActivity extends Activity implements View.OnDragListener {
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
            return event.getClipDescription().hasMimeType("text/plain");
        }
        if (action == DragEvent.ACTION_DROP) {
            ClipData clip = event.getClipData();
            if (clip.getItemCount() != 1) return false;
            ClipData.Item item = clip.getItemAt(0);
            Uri uri = item.getUri();
            if (!"content".equals(uri.getScheme())) return false;
            String type = getContentResolver().getType(uri);
            if (!"text/plain".equals(type)) return false;
            mime.setText(type);
            target.setText(item.coerceToText(this));
            return true;
        }
        if (action == DragEvent.ACTION_DRAG_ENDED && event.getResult()) {
            state.setText("Received once");
        }
        return true;
    }
}
