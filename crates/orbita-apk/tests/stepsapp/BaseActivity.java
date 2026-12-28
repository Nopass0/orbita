package dev.orbita.reading;

import android.app.Activity;
import android.app.Application;
import android.content.Context;
import android.os.Bundle;
import android.widget.TextView;

/** A base in another Java package, compiled into classes2.dex. */
public abstract class BaseActivity extends Activity {
    protected int pagesPerTap = 1;
    protected TextView progress;

    protected BaseActivity() {
        super();
    }

    @Override
    protected void onCreate(Bundle state) {
        super.onCreate(state);
        Activity screen = this;
        Application app = screen.getApplication();
        Context context = screen.getApplicationContext();
        if (app != null && app == context && context != screen) {
            setTitle(app.getPackageName());
        } else {
            setTitle("Error");
        }
        progress = new TextView(this);
    }
}
