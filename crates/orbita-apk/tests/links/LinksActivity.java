package dev.orbita.links;

import android.app.Activity;
import android.content.Intent;
import android.net.Uri;
import android.os.Bundle;
import android.view.View;
import android.widget.EditText;

/** This Activity can request navigation. It has no INTERNET or install permission. */
public final class LinksActivity extends Activity implements View.OnClickListener {
    private EditText entry;

    @Override
    protected void onCreate(Bundle state) {
        super.onCreate(state);
        setContentView(R.layout.main);
        entry = (EditText) findViewById(R.id.entry);
        findViewById(R.id.review).setOnClickListener(this);
        findViewById(R.id.example).setOnClickListener(this);
    }

    @Override
    public void onClick(View view) {
        String url;
        if (view.getId() == R.id.example) {
            url = "https://github.com/Appliberated/HelloWorldSelfAware/releases/download/"
                + "v1.1.0/HelloWorldSelfAware-1.1.0-android.apk";
        } else {
            url = entry.getText().toString();
        }
        startActivity(new Intent(Intent.ACTION_VIEW, Uri.parse(url)));
    }
}
