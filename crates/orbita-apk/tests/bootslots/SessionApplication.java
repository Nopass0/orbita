package dev.orbita.bootslots;

import android.app.Application;
import android.content.Context;

/** Keep both typed static references local to this Application. */
public final class SessionApplication extends Application {
    public static SessionApplication instance;
    public static volatile Context context;

    @Override public void onCreate() {
        instance = this;
        try {
            context = instance.getApplicationContext();
        } catch (Throwable ignored) {
            // The SDK permits a handler even when the local getter is infallible.
        }
        Context current = context;
        super.onCreate();
        Session.open(current);
    }
}
