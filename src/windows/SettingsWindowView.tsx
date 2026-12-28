import type { UseIntegrationsResult } from "../hooks/useIntegrations";
import { useIntegrationFeatures } from "../hooks/useIntegrationFeatures";
import { useRuntimeSettings } from "../hooks/useRuntimeSettings";
import SettingsTabs, {
  type SettingsTabId,
} from "../components/settings/SettingsTabs";
import GeneralTab from "../components/settings/GeneralTab";
import IntegrationsTab from "../components/settings/IntegrationsTab";
import ContextTab from "../components/settings/ContextTab";
import PerformanceTab from "../components/settings/PerformanceTab";
import WebTab from "../components/settings/WebTab";
import "../styles/settings.css";

interface SettingsWindowViewProps {
  // The tab lives in the Manage shell so a `settings:<tab>` deep link can
  // retarget an already-open workspace.
  tab: SettingsTabId;
  onTabChange: (id: SettingsTabId) => void;
  integrations: UseIntegrationsResult;
}

function SettingsWindowView({
  tab: active,
  onTabChange,
  integrations,
}: SettingsWindowViewProps) {
  const features = useIntegrationFeatures();
  const runtime = useRuntimeSettings();

  return (
    <div className="settings-window">
      <SettingsTabs active={active} onChange={onTabChange} />
      <div className="settings-content">
        {active === "general" && (
          <GeneralTab runtime={runtime} />
        )}
        {active === "integrations" && (
          <IntegrationsTab
            integrations={integrations}
            features={features}
            runtime={runtime}
          />
        )}
        {active === "context" && (
          <ContextTab integrations={integrations} features={features} />
        )}
        {active === "performance" && <PerformanceTab runtime={runtime} />}
        {active === "web" && <WebTab />}
      </div>
    </div>
  );
}

export default SettingsWindowView;
