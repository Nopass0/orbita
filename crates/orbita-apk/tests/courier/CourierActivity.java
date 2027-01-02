package dev.orbita.courier;

import android.app.Activity;
import android.app.PendingIntent;
import android.content.Intent;
import android.content.pm.PackageInfo;
import android.content.pm.PackageInstaller;
import android.net.Uri;
import android.os.Bundle;
import android.view.View;
import android.widget.TextView;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;

/** Stage one archive from a picker. Hand off only on a second user gesture. */
public final class CourierActivity extends Activity {
    private int ticket;
    private TextView status;
    private TextView detail;

    @Override protected void onCreate(Bundle state) {
        super.onCreate(state);
        setContentView(R.layout.main);
        status = (TextView) findViewById(R.id.status);
        detail = (TextView) findViewById(R.id.detail);
    }

    public void choose(View button) {
        Intent request = new Intent(Intent.ACTION_GET_CONTENT);
        request.setType("application/vnd.android.package-archive");
        request.addCategory(Intent.CATEGORY_OPENABLE);
        startActivityForResult(request, 17);
    }

    @Override protected void onActivityResult(int code, int result, Intent data) {
        ticket = 0;
        detail.setText("");
        if (code != 17 || result != RESULT_OK) {
            status.setText(R.string.cancel);
            return;
        }
        Uri uri = data.getData();
        PackageInfo info = getPackageManager().getPackageArchiveInfo(uri.getPath(), 0);
        if (info == null) {
            status.setText(R.string.invalid);
            return;
        }
        PackageInstaller installer = getPackageManager().getPackageInstaller();
        PackageInstaller.SessionParams params = new PackageInstaller.SessionParams(
            PackageInstaller.SessionParams.MODE_FULL_INSTALL);
        params.setAppPackageName(info.packageName);
        try {
            int id = installer.createSession(params);
            PackageInstaller.Session session = installer.openSession(id);
            InputStream input = getContentResolver().openInputStream(uri);
            OutputStream output = session.openWrite("base.apk", 0, -1);
            byte[] buffer = new byte[4096];
            int length;
            while ((length = input.read(buffer)) > 0) {
                output.write(buffer, 0, length);
            }
            session.fsync(output);
            input.close();
            output.close();
            session.close();
            ticket = id;
            status.setText(info.packageName);
            detail.setText(R.string.ready);
        } catch (IOException e) {
            status.setText(R.string.invalid);
        }
    }

    public void review(View button) throws IOException {
        if (ticket == 0) return;
        PackageInstaller installer = getPackageManager().getPackageInstaller();
        PackageInstaller.Session session = installer.openSession(ticket);
        Intent statusIntent = new Intent("dev.orbita.courier.INSTALL_STATUS");
        statusIntent.setPackage(getPackageName());
        PendingIntent target = PendingIntent.getBroadcast(
            this, ticket, statusIntent, PendingIntent.FLAG_UPDATE_CURRENT | PendingIntent.FLAG_MUTABLE);
        session.commit(target.getIntentSender());
        session.close();
        ticket = 0;
    }

    public void discard(View button) {
        if (ticket == 0) return;
        getPackageManager().getPackageInstaller().abandonSession(ticket);
        ticket = 0;
        status.setText(R.string.discarded);
        detail.setText("");
    }
}
