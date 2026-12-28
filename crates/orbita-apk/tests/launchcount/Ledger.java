package dev.orbita.launchcount;

import android.content.Context;
import android.content.SharedPreferences;

/** Both entry points live in classes2.dex and run before the first Activity. */
final class Ledger {
    static void open(Context context) {
        context.getSharedPreferences("log", Context.MODE_PRIVATE).edit()
                .putString("owner", context.getPackageName()).apply();
    }

    static void record(Context context) {
        SharedPreferences log = context.getSharedPreferences("log", Context.MODE_PRIVATE);
        int count = log.getInt("count", 0);
        log.edit().putInt("count", count + 1).apply();
    }
}
