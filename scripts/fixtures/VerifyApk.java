import com.android.apksig.ApkVerifier;
import java.io.File;
import java.security.MessageDigest;
import java.util.HexFormat;

/**
 * Check the pinned public Android test release. Only the Android apksig
 * library belongs on the class path. The APK is a data file.
 */
public final class VerifyApk {
    private static final String CERT_SHA256 =
            "fa0b27bf49cd316a0f59d7177c92e35acf43f4f80745072f4c1af6f8cc82f486";

    private static final String TOAST_SHA256 =
            "d2f3fff31b2d8892f485ddbfabce0838805f9e3ece5016ea29da4ba348c80592";

    private static final String QRMAN_SHA256 =
            "c872bf96d24b294023be1a03758269304dc59958f691a65bcd7931f027e37ebb";

    public static void main(String[] args) throws Exception {
        boolean qrman = args.length == 2 && args[1].equals("--qrman");
        boolean toast = args.length == 2 && args[1].equals("--toast");
        if (!qrman && !toast && args.length != 1) throw new IllegalArgumentException("expected APK");
        ApkVerifier.Result result = new ApkVerifier.Builder(new File(args[0])).build().verify();
        if (!result.isVerified() || (!qrman && !result.isVerifiedUsingV1Scheme())
                || !result.isVerifiedUsingV2Scheme() || result.getSignerCertificates().size() != 1) {
            throw new IllegalArgumentException("unexpected Android signature");
        }
        byte[] cert = result.getSignerCertificates().get(0).getEncoded();
        byte[] hash = MessageDigest.getInstance("SHA-256").digest(cert);
        String expected = qrman ? QRMAN_SHA256 : toast ? TOAST_SHA256 : CERT_SHA256;
        if (!HexFormat.of().formatHex(hash).equals(expected)) {
            throw new IllegalArgumentException("unexpected test release signer");
        }
        System.out.println(qrman ? "QRMAN_APK_V2_PASS"
                : toast ? "TOAST_APK_SIGNATURE_V1_V2_PASS" : "APK_RELEASE_SIGNATURE_V1_V2_PASS");
    }
}
