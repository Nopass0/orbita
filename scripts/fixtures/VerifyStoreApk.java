import com.android.apksig.ApkVerifier;
import java.io.File;
import java.security.MessageDigest;
import java.util.HexFormat;

/** Test-only pins for the exact upstream releases in the QEMU Android probes. */
public final class VerifyStoreApk {
    public static void main(String[] args) throws Exception {
        if (args.length != 2) throw new IllegalArgumentException("expected product and APK");
        String signer = switch (args[0]) {
            case "droidify" -> "ed8859c55af311162658b94af982b9f091dcd27628d4de3486d1217ebf3c9935";
            case "neostore" -> "c5860146138b7799bb9d0617c398c1e5241550f558252a3f97b2a51f15263ef7";
            case "updater" -> "908b37882581e821f01ae344f92847b122e12b4d17eef967cbd8e2ab18cbd75a";
            case "orbitcounter" -> "515c01e08ffb015a365642c73903bee21b63b672b338839b567d508583850e1b";
            case "plantlight" -> "f3738a545e0f0115b0d3b93c2e7a5d9596a9598bf1dfda3ce7619d94a2c5b83e";
            case "gallery" -> "dd318cf1665d1bf8bbfb008309857eef02c02b4e115b4d254e2514ffab9c71d9";
            case "telegram-x" -> "eb801a303294ba02a84d030ebb1216c438ac985ad4b89208e32d7a7190dcdd33";
            case "lightmeter" -> "9d438b72708b8e2b26bf274387331afb5685f45c8f3e72654bd2324d0798b629";
            case "linkcopier" -> "ac5fcd356cc6e4bf8fc4d036e4fb36bb25cb3fbae32c907569606affd3662670";
            case "sview" -> "f04f50ee6bf2e3e70d6621beeb4651260cb72fcb95f37f0d898121f1b5dd4897";
            case "documents" -> "df26e3cf4c9cf7bc996d28fd46cd724a484860ce052d4d475539ac65afb56597";
            default -> throw new IllegalArgumentException("unknown test product");
        };
        ApkVerifier.Result result = new ApkVerifier.Builder(new File(args[1])).build().verify();
        if (!result.isVerified() || !result.isVerifiedUsingV2Scheme()
                || ((args[0].equals("documents") || args[0].equals("telegram-x")
                    || args[0].equals("linkcopier"))
                    && !result.isVerifiedUsingV3Scheme())
                || result.getSignerCertificates().size() != 1) {
            throw new IllegalArgumentException("unexpected Android signature");
        }
        byte[] cert = result.getSignerCertificates().get(0).getEncoded();
        byte[] hash = MessageDigest.getInstance("SHA-256").digest(cert);
        if (!HexFormat.of().formatHex(hash).equals(signer)) {
            throw new IllegalArgumentException("unexpected test release signer");
        }
        System.out.println(switch (args[0]) {
            case "orbitcounter" -> "ORBITCOUNTER_SIGNATURE_V2_PASS";
            case "plantlight" -> "PLANTLIGHT_SIGNATURE_V2_PASS";
            case "documents" -> "DOCUMENTS_SIGNATURE_V2_V3_PASS";
            case "linkcopier" -> "LINKCOPIER_SIGNATURE_V2_V3_PASS";
            case "lightmeter" -> "LIGHTMETER_SIGNATURE_V2_PASS";
            case "sview" -> "SVIEW_SIGNATURE_V2_PASS";
            case "telegram-x" -> "TELEGRAM_X_SIGNATURE_V2_V3_PASS";
            default -> "STORE_SIGNATURE_V2_PASS " + args[0];
        });
    }
}
