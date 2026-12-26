package dev.orbita.web;

import android.app.Activity;
import android.os.Bundle;
import android.webkit.WebView;

public final class WebActivity extends Activity {
    private WebView web;

    @Override public void onCreate(Bundle saved) {
        super.onCreate(saved);
        setContentView(R.layout.main);
        web = (WebView)findViewById(R.id.web);
        web.setWebChromeClient(new BrowserClient(this));
        web.getSettings().setJavaScriptEnabled(true);
        web.getSettings().setDomStorageEnabled(true);
        web.getSettings().setAllowFileAccess(true);
        web.setOverScrollMode(2);
        web.loadUrl("http://10.0.2.2:8964/index.html");
    }
}
