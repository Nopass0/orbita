package dev.orbita.folders;

import android.app.Activity;
import android.content.Intent;
import android.net.Uri;
import android.os.Bundle;
import android.provider.DocumentsContract;

/** Ask the system document browser to display the primary directory. */
public final class FoldersActivity extends Activity {
    @Override protected void onCreate(Bundle saved) {
        super.onCreate(saved);
        Uri directory = DocumentsContract.buildDocumentUri(
                "com.android.externalstorage.documents", "primary:");
        Intent view = new Intent(Intent.ACTION_VIEW);
        view.setDataAndType(directory, DocumentsContract.Document.MIME_TYPE_DIR);
        Intent missing = new Intent(view).setPackage("dev.orbita.unavailable");
        if (missing.resolveActivity(getPackageManager()) == null &&
                view.resolveActivity(getPackageManager()) != null) {
            startActivity(view);
        }
        finish();
    }
}
