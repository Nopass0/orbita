package dev.orbita.launchcount;

import android.app.Application;
import android.content.Context;

public final class CountApplication extends Application {
    @Override protected void attachBaseContext(Context base) {
        super.attachBaseContext(base);
        Ledger.open(this);
    }

    @Override public final void onCreate() {
        super.onCreate();
        Ledger.record(getApplicationContext());
    }
}
