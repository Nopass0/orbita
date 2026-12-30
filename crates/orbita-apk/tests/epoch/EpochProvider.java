package dev.orbita.epoch;

import android.content.ContentProvider;
import android.content.ContentValues;
import android.database.Cursor;
import android.net.Uri;

import android.os.SystemClock;
import java.util.concurrent.atomic.AtomicBoolean;

/** Sample the system once, before the first provider object exists. */
public final class EpochProvider extends ContentProvider {
    public static final ClockSample sample;
    public static final AtomicBoolean started;

    static {
        long utc = System.currentTimeMillis();
        long elapsed = SystemClock.elapsedRealtime();
        long awake = SystemClock.uptimeMillis();
        sample = new ClockSample(utc, elapsed, awake);
        started = new AtomicBoolean(false);
    }

    @Override public boolean onCreate() {
        started.set(sample.ready());
        return started.get();
    }

    // There are no externally accessible records or paths.
    @Override public String getType(Uri uri) { return null; }
    @Override public Uri insert(Uri uri, ContentValues values) { return null; }
    @Override public Cursor query(Uri uri, String[] projection, String where,
            String[] args, String order) { return null; }
    @Override public int delete(Uri uri, String where, String[] args) { return 0; }
    @Override public int update(Uri uri, ContentValues values, String where, String[] args) {
        return 0;
    }
}
