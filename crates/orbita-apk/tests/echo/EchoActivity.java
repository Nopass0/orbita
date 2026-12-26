package dev.orbita.echo;

import android.app.Activity;
import android.content.ClipData;
import android.content.ClipboardManager;
import android.content.Intent;
import android.os.Bundle;
import android.widget.Toast;

/** One-shot text processor. No launcher, permissions, persistent state or links. */
public final class EchoActivity extends Activity {
    @Override
    protected void onCreate(Bundle state) {
        super.onCreate(state);
        Intent request = getIntent();
        if (Intent.ACTION_SEND.equals(request.getAction())
                && "text/plain".equals(request.getType()) && request.getData() == null) {
            String line = request.getStringExtra(Intent.EXTRA_TEXT);
            ClipboardManager local = (ClipboardManager) getSystemService(CLIPBOARD_SERVICE);
            local.setPrimaryClip(ClipData.newPlainText("Echo", "Echo: " + line));
            Toast.makeText(this, "Message received", Toast.LENGTH_SHORT).show();
        }
        finish();
    }
}
