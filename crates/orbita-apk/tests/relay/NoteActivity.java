package dev.orbita.relay;

import android.app.Activity;
import android.content.ClipData;
import android.content.ClipboardManager;
import android.content.Intent;
import android.net.Uri;
import android.os.Bundle;
import android.widget.Button;
import android.widget.LinearLayout;
import android.widget.TextView;

public final class NoteActivity extends Activity {
    public static final boolean DEBUG = false;
    public static final boolean FEATURE = true;

    @Override protected void onCreate(Bundle saved) {
        super.onCreate(saved);
        if (!Intent.ACTION_SEND.equals(getIntent().getAction())) {
            TextView help = new TextView(this);
            help.setText(lastCopy());
            setContentView(help);
            return;
        }
        String note = getIntent().getStringExtra(Intent.EXTRA_TEXT);
        LinearLayout body = new LinearLayout(this);
        body.setOrientation(LinearLayout.VERTICAL);
        TextView caption = new TextView(this);
        caption.setText("Note\n" + note);
        Button keep = new Button(this);
        keep.setText("Keep here");
        keep.setLayoutParams(new LinearLayout.LayoutParams(-1, 0, .75f));
        keep.setOnClickListener(v -> {
            ClipboardManager clip = (ClipboardManager) getSystemService(CLIPBOARD_SERVICE);
            clip.setPrimaryClip(ClipData.newPlainText("Note", note));
            caption.setText("Private\n" + lastCopy());
        });
        Button send = new Button(this);
        send.setText("Forward");
        send.setLayoutParams(new LinearLayout.LayoutParams(-1, 0, .25f));
        send.setOnClickListener(v -> {
            Intent target = new Intent(Intent.ACTION_SEND);
            target.setClassName("dev.orbita.absent", "dev.orbita.absent.Receiver");
            target.setData(Uri.parse("https://example.org/"));
            startActivity(target);
        });
        body.addView(caption);
        body.addView(keep);
        body.addView(send);
        setContentView(body);
    }

    private String lastCopy() {
        ClipboardManager clip = (ClipboardManager) getSystemService(CLIPBOARD_SERVICE);
        ClipData data = clip.getPrimaryClip();
        if (data == null || data.getItemCount() == 0) return "Share a note";
        return data.getItemAt(0).coerceToText(getApplicationContext()).toString();
    }
}
