package dev.orbita.web;

import android.webkit.JsResult;
import android.webkit.WebChromeClient;
import android.webkit.WebView;
import android.widget.Toast;

public final class BrowserClient extends WebChromeClient {
    private final WebActivity owner;
    public BrowserClient(WebActivity activity) {
        owner = activity;
    }

    @Override public boolean onJsAlert(WebView view, String url, String message, JsResult result) {
        Toast.makeText(owner, "Android · ".concat(message), Toast.LENGTH_SHORT).show();
        result.confirm();
        return true;
    }
}
