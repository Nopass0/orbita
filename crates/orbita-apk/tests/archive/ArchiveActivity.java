package dev.orbita.archive;

import android.app.Activity;
import android.content.Intent;
import android.content.pm.PackageInfo;
import android.net.Uri;
import android.os.Bundle;
import android.view.View;
import android.widget.TextView;

/** Reads only a chosen download. An independent tap opens the native installer. */
public final class ArchiveActivity extends Activity implements View.OnClickListener {
    private TextView status;
    private TextView version;
    private Uri selected;

    @Override protected void onCreate(Bundle state) {
        super.onCreate(state);
        setContentView(R.layout.main);
        status = (TextView) findViewById(R.id.status);
        version = (TextView) findViewById(R.id.version);
        findViewById(R.id.choose).setOnClickListener(this);
        findViewById(R.id.review).setOnClickListener(this);
    }

    @Override public void onClick(View button) {
        if (button.getId() == R.id.choose) {
            Intent request = new Intent(Intent.ACTION_GET_CONTENT);
            request.setType("application/vnd.android.package-archive");
            request.addCategory(Intent.CATEGORY_OPENABLE);
            startActivityForResult(request, 17);
        } else if (selected != null) {
            Intent open = new Intent(Intent.ACTION_VIEW);
            open.setDataAndType(selected, "application/vnd.android.package-archive");
            open.addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION);
            startActivity(open);
        }
    }

    @Override protected void onActivityResult(int code, int result, Intent data) {
        selected = null;
        if (code == 17 && result == RESULT_OK) {
            Uri uri = data.getData();
            PackageInfo info = getPackageManager().getPackageArchiveInfo(uri.getPath(), 0);
            if (info != null) {
                status.setText(info.packageName);
                version.setText(info.versionName == null ? "" : info.versionName);
                selected = uri;
                return;
            }
        }
        status.setText(R.string.cancel);
        version.setText("");
    }
}
