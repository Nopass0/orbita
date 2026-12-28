package dev.orbita.sessionowner;

import android.app.Application;

public final class SessionApplication extends Application {
    @Override public final void onCreate() {
        super.onCreate();
        Session.open(getApplicationContext());
    }
}
