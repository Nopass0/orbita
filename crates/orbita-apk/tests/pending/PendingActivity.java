package dev.orbita.pending;

import android.Manifest;
import android.app.Activity;
import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.content.Intent;
import android.content.pm.PackageManager;
import android.os.Bundle;
import android.view.View;
import android.widget.TextView;

/** Launch a private Activity only from the notification. */
public final class PendingActivity extends Activity implements View.OnClickListener {
    private TextView status;

    @Override protected void onCreate(Bundle saved) {
        super.onCreate(saved);
        setContentView(R.layout.main);
        status = (TextView) findViewById(R.id.status);
        findViewById(R.id.notify_order).setOnClickListener(this);
    }

    @Override public void onClick(View view) {
        if (checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS)
                == PackageManager.PERMISSION_GRANTED) {
            post();
        } else {
            requestPermissions(new String[]{Manifest.permission.POST_NOTIFICATIONS}, 35);
        }
    }

    @Override public void onRequestPermissionsResult(int code, String[] names, int[] results) {
        if (code == 35 && results.length == 1 && results[0] == PackageManager.PERMISSION_GRANTED) {
            post();
        } else {
            status.setText("Denied");
        }
    }

    private void post() {
        NotificationManager manager = getSystemService(NotificationManager.class);
        manager.createNotificationChannel(new NotificationChannel(
                "orders", "Orders", NotificationManager.IMPORTANCE_DEFAULT));
        Intent target = new Intent(this, DetailActivity.class);
        PendingIntent detail = PendingIntent.getActivity(this, 3, target, PendingIntent.FLAG_IMMUTABLE);
        Notification notice = new Notification.Builder(this, "orders")
            .setSmallIcon(android.R.drawable.ic_dialog_info)
            .setContentTitle("Order 24")
            .setContentText("Tap to view delivery details")
            .setAutoCancel(true)
            .setContentIntent(detail).build();
        manager.notify("order", 24, notice);
        status.setText("Tap the notification");
    }
}
