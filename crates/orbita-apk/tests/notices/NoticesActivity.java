package dev.orbita.notices;

import android.Manifest;
import android.app.Activity;
import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.content.pm.PackageManager;
import android.os.Bundle;
import android.view.View;
import android.widget.TextView;

/** Exercise the public Android API. No dependency on the Orbita runtime. */
public final class NoticesActivity extends Activity implements View.OnClickListener {
    private TextView status;

    @Override protected void onCreate(Bundle state) {
        super.onCreate(state);
        setContentView(R.layout.main);
        status = (TextView) findViewById(R.id.status);
        findViewById(R.id.post).setOnClickListener(this);
        findViewById(R.id.update).setOnClickListener(this);
        findViewById(R.id.cancel).setOnClickListener(this);
        findViewById(R.id.remove).setOnClickListener(this);
        NotificationManager service = getSystemService(NotificationManager.class);
        service.createNotificationChannel(
            new NotificationChannel("parcels", "Packages", NotificationManager.IMPORTANCE_DEFAULT));
    }

    @Override public void onClick(View button) {
        int id = button.getId();
        NotificationManager service = (NotificationManager) getSystemService(NOTIFICATION_SERVICE);
        if (id == R.id.cancel) {
            service.cancel(52);
            status.setText("Cancelled");
        } else if (id == R.id.remove) {
            service.cancelAll();
            status.setText("Cleared");
        } else if (checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS)
                == PackageManager.PERMISSION_GRANTED) {
            send(id == R.id.update);
        } else {
            requestPermissions(new String[] { Manifest.permission.POST_NOTIFICATIONS },
                id == R.id.update ? 14 : 13);
        }
    }

    @Override public void onRequestPermissionsResult(int code, String[] names, int[] result) {
        if (names.length == 1 && names[0].equals(Manifest.permission.POST_NOTIFICATIONS)
                && result.length == 1 && result[0] == PackageManager.PERMISSION_GRANTED) {
            send(code == 14);
        } else {
            status.setText("Denied");
        }
    }

    private void send(boolean collected) {
        NotificationManager service = getSystemService(NotificationManager.class);
        if (!service.areNotificationsEnabled()) {
            status.setText("Disabled");
            return;
        }
        String message = collected ? "Parcel collected" : "Ready for pickup";
        Notification notice = new Notification.Builder(this, "parcels")
            .setSmallIcon(android.R.drawable.ic_dialog_info)
            .setContentTitle("Parcel").setContentText(message).build();
        service.notify(52, notice);
        status.setText(message);
    }
}
