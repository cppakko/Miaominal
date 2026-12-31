use super::*;

pub(in crate::ui) fn web_search_provider_kind_label_key(
    kind: WebSearchProviderKind,
) -> &'static str {
    match kind {
        WebSearchProviderKind::Tavily => "settings.web_search.kinds.tavily",
        WebSearchProviderKind::Exa => "settings.web_search.kinds.exa",
        WebSearchProviderKind::Bocha => "settings.web_search.kinds.bocha",
        WebSearchProviderKind::Zhipu => "settings.web_search.kinds.zhipu",
        WebSearchProviderKind::SearXng => "settings.web_search.kinds.sear_xng",
    }
}

pub(in crate::ui) fn web_search_endpoint_placeholder(kind: WebSearchProviderKind) -> String {
    let key = match kind {
        WebSearchProviderKind::Tavily => "settings.web_search.placeholders.endpoint_tavily",
        WebSearchProviderKind::Exa => "settings.web_search.placeholders.endpoint_exa",
        WebSearchProviderKind::Bocha => "settings.web_search.placeholders.endpoint_bocha",
        WebSearchProviderKind::Zhipu => "settings.web_search.placeholders.endpoint_zhipu",
        WebSearchProviderKind::SearXng => "settings.web_search.placeholders.endpoint_sear_xng",
    };
    i18n::string(key)
}
