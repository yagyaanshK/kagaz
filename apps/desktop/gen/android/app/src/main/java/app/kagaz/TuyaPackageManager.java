package app.kagaz;

import android.annotation.SuppressLint;
import android.content.ComponentName;
import android.content.Intent;
import android.content.IntentFilter;
import android.content.pm.ActivityInfo;
import android.content.pm.ApplicationInfo;
import android.content.pm.ChangedPackages;
import android.content.pm.FeatureInfo;
import android.content.pm.InstrumentationInfo;
import android.content.pm.PackageInfo;
import android.content.pm.PackageInstaller;
import android.content.pm.PackageManager;
import android.content.pm.PermissionGroupInfo;
import android.content.pm.PermissionInfo;
import android.content.pm.ProviderInfo;
import android.content.pm.ResolveInfo;
import android.content.pm.ServiceInfo;
import android.content.pm.SharedLibraryInfo;
import android.content.pm.Signature;
import android.content.pm.VersionedPackage;
import android.content.res.Resources;
import android.content.res.XmlResourceParser;
import android.graphics.Rect;
import android.graphics.drawable.Drawable;
import android.os.UserHandle;
import java.util.List;

/**
 * The phone's PackageManager, except that the app's signing certificate reads
 * back as the one it is given. Tuya's library reads it with
 * getPackageInfo(name, GET_SIGNATURES).signatures[0]; every other question goes
 * to the real one.
 *
 * PackageManager is abstract, so each of its methods has to be here. The list
 * below is Android 17's (compileSdk 37); a later SDK that adds one fails to
 * compile, with its name.
 */
@SuppressLint("NewApi")
@SuppressWarnings("deprecation")
final class TuyaPackageManager extends PackageManager {
    private final PackageManager real;
    private final byte[] certificate;

    TuyaPackageManager(PackageManager real, byte[] certificate) {
        this.real = real;
        this.certificate = certificate;
    }

    @Override public PackageInfo getPackageInfo(String name, int flags) {
        PackageInfo info = new PackageInfo();
        info.packageName = name;
        info.signatures = new Signature[] { new Signature(certificate) };
        return info;
    }

    @Override public void addPackageToPreferred(String p0) { real.addPackageToPreferred(p0); }
    @Override public boolean addPermission(PermissionInfo p0) { return real.addPermission(p0); }
    @Override public boolean addPermissionAsync(PermissionInfo p0) { return real.addPermissionAsync(p0); }
    @Override public void addPreferredActivity(IntentFilter p0, int p1, ComponentName[] p2, ComponentName p3) { real.addPreferredActivity(p0, p1, p2, p3); }
    @Override public boolean canRequestPackageInstalls() { return real.canRequestPackageInstalls(); }
    @Override public String[] canonicalToCurrentPackageNames(String[] p0) { return real.canonicalToCurrentPackageNames(p0); }
    @Override public int checkPermission(String p0, String p1) { return real.checkPermission(p0, p1); }
    @Override public int checkSignatures(int p0, int p1) { return real.checkSignatures(p0, p1); }
    @Override public int checkSignatures(String p0, String p1) { return real.checkSignatures(p0, p1); }
    @Override public void clearInstantAppCookie() { real.clearInstantAppCookie(); }
    @Override public void clearPackagePreferredActivities(String p0) { real.clearPackagePreferredActivities(p0); }
    @Override public String[] currentToCanonicalPackageNames(String[] p0) { return real.currentToCanonicalPackageNames(p0); }
    @Override public void extendVerificationTimeout(int p0, int p1, long p2) { real.extendVerificationTimeout(p0, p1, p2); }
    @Override public Drawable getActivityBanner(ComponentName p0) throws NameNotFoundException { return real.getActivityBanner(p0); }
    @Override public Drawable getActivityBanner(Intent p0) throws NameNotFoundException { return real.getActivityBanner(p0); }
    @Override public Drawable getActivityIcon(ComponentName p0) throws NameNotFoundException { return real.getActivityIcon(p0); }
    @Override public Drawable getActivityIcon(Intent p0) throws NameNotFoundException { return real.getActivityIcon(p0); }
    @Override public ActivityInfo getActivityInfo(ComponentName p0, int p1) throws NameNotFoundException { return real.getActivityInfo(p0, p1); }
    @Override public Drawable getActivityLogo(ComponentName p0) throws NameNotFoundException { return real.getActivityLogo(p0); }
    @Override public Drawable getActivityLogo(Intent p0) throws NameNotFoundException { return real.getActivityLogo(p0); }
    @Override public List<PermissionGroupInfo> getAllPermissionGroups(int p0) { return real.getAllPermissionGroups(p0); }
    @Override public Drawable getApplicationBanner(ApplicationInfo p0) { return real.getApplicationBanner(p0); }
    @Override public Drawable getApplicationBanner(String p0) throws NameNotFoundException { return real.getApplicationBanner(p0); }
    @Override public int getApplicationEnabledSetting(String p0) { return real.getApplicationEnabledSetting(p0); }
    @Override public Drawable getApplicationIcon(ApplicationInfo p0) { return real.getApplicationIcon(p0); }
    @Override public Drawable getApplicationIcon(String p0) throws NameNotFoundException { return real.getApplicationIcon(p0); }
    @Override public ApplicationInfo getApplicationInfo(String p0, int p1) throws NameNotFoundException { return real.getApplicationInfo(p0, p1); }
    @Override public CharSequence getApplicationLabel(ApplicationInfo p0) { return real.getApplicationLabel(p0); }
    @Override public Drawable getApplicationLogo(ApplicationInfo p0) { return real.getApplicationLogo(p0); }
    @Override public Drawable getApplicationLogo(String p0) throws NameNotFoundException { return real.getApplicationLogo(p0); }
    @Override public ChangedPackages getChangedPackages(int p0) { return real.getChangedPackages(p0); }
    @Override public int getComponentEnabledSetting(ComponentName p0) { return real.getComponentEnabledSetting(p0); }
    @Override public Drawable getDefaultActivityIcon() { return real.getDefaultActivityIcon(); }
    @Override public Drawable getDrawable(String p0, int p1, ApplicationInfo p2) { return real.getDrawable(p0, p1, p2); }
    @Override public List<ApplicationInfo> getInstalledApplications(int p0) { return real.getInstalledApplications(p0); }
    @Override public List<PackageInfo> getInstalledPackages(int p0) { return real.getInstalledPackages(p0); }
    @Override public String getInstallerPackageName(String p0) { return real.getInstallerPackageName(p0); }
    @Override public byte[] getInstantAppCookie() { return real.getInstantAppCookie(); }
    @Override public int getInstantAppCookieMaxBytes() { return real.getInstantAppCookieMaxBytes(); }
    @Override public InstrumentationInfo getInstrumentationInfo(ComponentName p0, int p1) throws NameNotFoundException { return real.getInstrumentationInfo(p0, p1); }
    @Override public Intent getLaunchIntentForPackage(String p0) { return real.getLaunchIntentForPackage(p0); }
    @Override public Intent getLeanbackLaunchIntentForPackage(String p0) { return real.getLeanbackLaunchIntentForPackage(p0); }
    @Override public String getNameForUid(int p0) { return real.getNameForUid(p0); }
    @Override public int[] getPackageGids(String p0) throws NameNotFoundException { return real.getPackageGids(p0); }
    @Override public int[] getPackageGids(String p0, int p1) throws NameNotFoundException { return real.getPackageGids(p0, p1); }
    @Override public PackageInfo getPackageInfo(VersionedPackage p0, int p1) throws NameNotFoundException { return real.getPackageInfo(p0, p1); }
    @Override public PackageInstaller getPackageInstaller() { return real.getPackageInstaller(); }
    @Override public int getPackageUid(String p0, int p1) throws NameNotFoundException { return real.getPackageUid(p0, p1); }
    @Override public String[] getPackagesForUid(int p0) { return real.getPackagesForUid(p0); }
    @Override public List<PackageInfo> getPackagesHoldingPermissions(String[] p0, int p1) { return real.getPackagesHoldingPermissions(p0, p1); }
    @Override public PermissionGroupInfo getPermissionGroupInfo(String p0, int p1) throws NameNotFoundException { return real.getPermissionGroupInfo(p0, p1); }
    @Override public PermissionInfo getPermissionInfo(String p0, int p1) throws NameNotFoundException { return real.getPermissionInfo(p0, p1); }
    @Override public int getPreferredActivities(List<IntentFilter> p0, List<ComponentName> p1, String p2) { return real.getPreferredActivities(p0, p1, p2); }
    @Override public List<PackageInfo> getPreferredPackages(int p0) { return real.getPreferredPackages(p0); }
    @Override public ProviderInfo getProviderInfo(ComponentName p0, int p1) throws NameNotFoundException { return real.getProviderInfo(p0, p1); }
    @Override public ActivityInfo getReceiverInfo(ComponentName p0, int p1) throws NameNotFoundException { return real.getReceiverInfo(p0, p1); }
    @Override public Resources getResourcesForActivity(ComponentName p0) throws NameNotFoundException { return real.getResourcesForActivity(p0); }
    @Override public Resources getResourcesForApplication(ApplicationInfo p0) throws NameNotFoundException { return real.getResourcesForApplication(p0); }
    @Override public Resources getResourcesForApplication(String p0) throws NameNotFoundException { return real.getResourcesForApplication(p0); }
    @Override public ServiceInfo getServiceInfo(ComponentName p0, int p1) throws NameNotFoundException { return real.getServiceInfo(p0, p1); }
    @Override public List<SharedLibraryInfo> getSharedLibraries(int p0) { return real.getSharedLibraries(p0); }
    @Override public FeatureInfo[] getSystemAvailableFeatures() { return real.getSystemAvailableFeatures(); }
    @Override public String[] getSystemSharedLibraryNames() { return real.getSystemSharedLibraryNames(); }
    @Override public CharSequence getText(String p0, int p1, ApplicationInfo p2) { return real.getText(p0, p1, p2); }
    @Override public Drawable getUserBadgedDrawableForDensity(Drawable p0, UserHandle p1, Rect p2, int p3) { return real.getUserBadgedDrawableForDensity(p0, p1, p2, p3); }
    @Override public Drawable getUserBadgedIcon(Drawable p0, UserHandle p1) { return real.getUserBadgedIcon(p0, p1); }
    @Override public CharSequence getUserBadgedLabel(CharSequence p0, UserHandle p1) { return real.getUserBadgedLabel(p0, p1); }
    @Override public XmlResourceParser getXml(String p0, int p1, ApplicationInfo p2) { return real.getXml(p0, p1, p2); }
    @Override public boolean hasSystemFeature(String p0) { return real.hasSystemFeature(p0); }
    @Override public boolean hasSystemFeature(String p0, int p1) { return real.hasSystemFeature(p0, p1); }
    @Override public boolean isInstantApp() { return real.isInstantApp(); }
    @Override public boolean isInstantApp(String p0) { return real.isInstantApp(p0); }
    @Override public boolean isPermissionRevokedByPolicy(String p0, String p1) { return real.isPermissionRevokedByPolicy(p0, p1); }
    @Override public boolean isSafeMode() { return real.isSafeMode(); }
    @Override public List<ResolveInfo> queryBroadcastReceivers(Intent p0, int p1) { return real.queryBroadcastReceivers(p0, p1); }
    @Override public List<ProviderInfo> queryContentProviders(String p0, int p1, int p2) { return real.queryContentProviders(p0, p1, p2); }
    @Override public List<InstrumentationInfo> queryInstrumentation(String p0, int p1) { return real.queryInstrumentation(p0, p1); }
    @Override public List<ResolveInfo> queryIntentActivities(Intent p0, int p1) { return real.queryIntentActivities(p0, p1); }
    @Override public List<ResolveInfo> queryIntentActivityOptions(ComponentName p0, Intent[] p1, Intent p2, int p3) { return real.queryIntentActivityOptions(p0, p1, p2, p3); }
    @Override public List<ResolveInfo> queryIntentContentProviders(Intent p0, int p1) { return real.queryIntentContentProviders(p0, p1); }
    @Override public List<ResolveInfo> queryIntentServices(Intent p0, int p1) { return real.queryIntentServices(p0, p1); }
    @Override public List<PermissionInfo> queryPermissionsByGroup(String p0, int p1) throws NameNotFoundException { return real.queryPermissionsByGroup(p0, p1); }
    @Override public void removePackageFromPreferred(String p0) { real.removePackageFromPreferred(p0); }
    @Override public void removePermission(String p0) { real.removePermission(p0); }
    @Override public ResolveInfo resolveActivity(Intent p0, int p1) { return real.resolveActivity(p0, p1); }
    @Override public ProviderInfo resolveContentProvider(String p0, int p1) { return real.resolveContentProvider(p0, p1); }
    @Override public ResolveInfo resolveService(Intent p0, int p1) { return real.resolveService(p0, p1); }
    @Override public void setApplicationCategoryHint(String p0, int p1) { real.setApplicationCategoryHint(p0, p1); }
    @Override public void setApplicationEnabledSetting(String p0, int p1, int p2) { real.setApplicationEnabledSetting(p0, p1, p2); }
    @Override public void setComponentEnabledSetting(ComponentName p0, int p1, int p2) { real.setComponentEnabledSetting(p0, p1, p2); }
    @Override public void setInstallerPackageName(String p0, String p1) { real.setInstallerPackageName(p0, p1); }
    @Override public void updateInstantAppCookie(byte[] p0) { real.updateInstantAppCookie(p0); }
    @Override public void verifyPendingInstall(int p0, int p1) { real.verifyPendingInstall(p0, p1); }
}
