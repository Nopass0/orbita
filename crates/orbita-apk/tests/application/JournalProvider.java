package dev.orbita.application;

import android.content.ContentProvider;
import android.content.ContentValues;
import android.content.Context;
import android.database.Cursor;
import android.net.Uri;

/** Initialize the private journal before JournalApplication consumes the marker. */
public final class JournalProvider extends ContentProvider {
    @Override public boolean onCreate() {
        Context context = getContext();
        context.getSharedPreferences("journal", Context.MODE_PRIVATE).edit()
                .putString("prepared_by", context.getPackageName()).apply();
        return true;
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
