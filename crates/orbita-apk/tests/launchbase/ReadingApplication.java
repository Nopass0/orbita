package dev.orbita.launchbase;

import android.content.Context;
import android.content.SharedPreferences;
import dev.orbita.bootstrap.SessionApplication;

/** Write one digit after each parent callback. */
public abstract class ReadingApplication extends SessionApplication {
    @Override protected void attachBaseContext(Context base) {
        super.attachBaseContext(base);
        SharedPreferences journal = getSharedPreferences("ledger", MODE_PRIVATE);
        int order = journal.getInt("order", 0);
        journal.edit().putInt("order", order * 10 + 2).apply();
    }

    @Override public void onCreate() {
        super.onCreate();
        SharedPreferences journal = getSharedPreferences("ledger", MODE_PRIVATE);
        int order = journal.getInt("order", 0);
        journal.edit().putInt("order", order * 10 + 4).apply();
    }
}
