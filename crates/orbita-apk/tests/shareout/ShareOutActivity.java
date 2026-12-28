package dev.orbita.shareout;

import android.app.Activity;
import android.content.Intent;
import android.os.Bundle;
import android.view.View;
import android.widget.EditText;

/** Send only the text entered for this tap, through the system picker. */
public final class ShareOutActivity extends Activity implements View.OnClickListener {
    private EditText entry;

    @Override protected void onCreate(Bundle state) {
        super.onCreate(state);
        setContentView(R.layout.main);
        entry = (EditText) findViewById(R.id.entry);
        findViewById(R.id.choose).setOnClickListener(this);
        findViewById(R.id.share).setOnClickListener(this);
    }

    @Override public void onClick(View view) {
        String text = entry.getText().toString();
        if (text.isEmpty()) return;
        Intent request = new Intent(Intent.ACTION_SEND).setType("text/plain");
        if (view.getId() == R.id.choose) {
            request.putExtra(Intent.EXTRA_TEXT, text);
            startActivity(Intent.createChooser(request, null));
            // The pending user decision must refer to the original snapshot.
            request.putExtra(Intent.EXTRA_TEXT, "changed");
        } else {
            request.putExtra(Intent.EXTRA_TEXT, (CharSequence) text);
            startActivity(request);
        }
    }
}
