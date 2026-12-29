package dev.orbita.byline;

import android.content.ContentResolver;
import android.database.Cursor;
import android.net.Uri;
import android.provider.OpenableColumns;

public final class FileName {
    private FileName() {}

    public static String read(Uri document, ContentResolver resolver) {
        String[] projection = new String[1];
        projection[0] = OpenableColumns.DISPLAY_NAME;
        Cursor row = resolver.query(document, projection, null, null, null);
        if (row == null) {
            return null;
        }
        String name = null;
        if (row.moveToFirst()) {
            name = row.getString(0);
        }
        row.close();
        return name;
    }
}
