package dev.orbita.application;

import android.app.Application;
import android.content.SharedPreferences;

/** Both screens must observe the same launch, including after Back. */
public final class JournalApplication extends Application {
    @Override public void onCreate() {
        super.onCreate();
        SharedPreferences journal = getApplicationContext()
                .getSharedPreferences("journal", MODE_PRIVATE);
        int count = journal.getInt("launches", 0);
        String owner = journal.getString("prepared_by", "missing provider");
        journal.edit().putInt("launches", count + 1)
                .putString("owner", owner).remove("prepared_by").apply();
    }
}
