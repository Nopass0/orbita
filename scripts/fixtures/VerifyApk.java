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

    public static void main(String[] args) throws Exception {
        if (args.length != 1) throw new IllegalArgumentException("expected APK");
        ApkVerifier.Result result = new ApkVerifier.Builder(new File(args[0])).build().verify();
        if (!result.isVerified() || !result.isVerifiedUsingV1Scheme()
                || !result.isVerifiedUsingV2Scheme() || result.getSignerCertificates().size() != 1) {
            throw new IllegalArgumentException("unexpected Android signature");
        }
        byte[] cert = result.getSignerCertificates().get(0).getEncoded();
        byte[] hash = MessageDigest.getInstance("SHA-256").digest(cert);
        if (!HexFormat.of().formatHex(hash).equals(CERT_SHA256)) {
            throw new IllegalArgumentException("unexpected test release signer");
        }
        System.out.println("APK_RELEASE_SIGNATURE_V1_V2_PASS");
    }
}
