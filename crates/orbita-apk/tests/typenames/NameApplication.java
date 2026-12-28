package dev.orbita.typenames;

import android.app.Application;

public final class NameApplication extends Application {
    @Override public final void onCreate() {
        super.onCreate();
        getApplicationContext().getClass();
    }
}
