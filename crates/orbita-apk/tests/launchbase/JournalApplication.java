package dev.orbita.bootstrap;

import android.app.Application;
import android.content.Context;
import android.content.SharedPreferences;

/** Start a fresh trace on attach, retaining only the previous launch count. */
abstract class JournalApplication extends Application {
    @Override protected void attachBaseContext(Context base) {
        super.attachBaseContext(base);
        getSharedPreferences("ledger", MODE_PRIVATE).edit()
                .putInt("order", 1).putString("owner", base.getPackageName()).apply();
    }

    @Override public void onCreate() {
        super.onCreate();
        SharedPreferences journal = getApplicationContext()
                .getSharedPreferences("ledger", MODE_PRIVATE);
        int order = journal.getInt("order", 0);
        int launches = journal.getInt("launches", 0);
        journal.edit().putInt("order", order * 10 + 3)
                .putInt("launches", launches + 1).apply();
    }
}
