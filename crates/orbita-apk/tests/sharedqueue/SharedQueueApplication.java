package dev.orbita.sharedqueue;

import android.app.Application;
import android.content.Context;
import android.os.Handler;

public final class SharedQueueApplication extends Application {
    public static volatile Context self;
    public static volatile Handler primary;

    @Override public void onCreate() {
        self = this;
        super.onCreate();
        primary = new Handler(self.getMainLooper());
    }
}
