//! Only bundled assets are eligible. Profile data never supplies a path or SVG.
use super::host_icon;
use crate::ui::{assets::AppIcon, i18n};
use gpui_kit::component::Icon;

pub(super) struct Glyph {
    pub id: &'static str,
    name: &'static str,
    keywords: &'static str,
    pub icon: fn() -> Icon,
}

impl Glyph {
    pub fn label(&self) -> String {
        if self.name.starts_with("hosts.") {
            i18n::string(self.name)
        } else {
            self.name.into()
        }
    }

    pub fn matches(&self, query: &str) -> bool {
        let text = format!("{} {} {}", self.id, self.label(), self.keywords).to_ascii_lowercase();
        query.split_whitespace().all(|part| text.contains(part))
    }
}

macro_rules! brand {
    ($id:literal, $label:literal, $aliases:literal) => {
        Glyph {
            id: $id,
            name: $label,
            keywords: $aliases,
            icon: || {
                Icon::default().data(include_bytes!(concat!(
                    env!("CARGO_MANIFEST_DIR"),
                    "/src/ui/assets/hosts/brands/",
                    $id,
                    ".svg"
                )))
            },
        }
    };
}

const GENERAL: &[Glyph] = &[
    Glyph {
        id: "server",
        name: "hosts.icon.server",
        keywords: "Server 服务器 host 主机",
        icon: || host_icon!("server"),
    },
    Glyph {
        id: "database",
        name: "hosts.icon.database",
        keywords: "Database 数据库 db sql",
        icon: || host_icon!("database"),
    },
    Glyph {
        id: "box",
        name: "hosts.icon.box",
        keywords: "Container 容器 box",
        icon: || host_icon!("box"),
    },
    Glyph {
        id: "layers",
        name: "hosts.icon.layers",
        keywords: "Cache 缓存 layers",
        icon: || host_icon!("layers"),
    },
    Glyph {
        id: "terminal",
        name: "hosts.icon.terminal",
        keywords: "Terminal 终端 ssh shell ci",
        icon: || host_icon!("terminal"),
    },
    Glyph {
        id: "network",
        name: "hosts.icon.network",
        keywords: "Network 网络 gateway 网关",
        icon: || host_icon!("network"),
    },
    Glyph {
        id: "archive",
        name: "hosts.icon.archive",
        keywords: "Archive 归档 backup 备份",
        icon: || host_icon!("archive"),
    },
    Glyph {
        id: "activity",
        name: "hosts.icon.activity",
        keywords: "Monitoring 监控 activity monitor",
        icon: || host_icon!("activity"),
    },
    Glyph {
        id: "cloud",
        name: "hosts.icon.cloud",
        keywords: "Cloud 云服务 云端",
        icon: || host_icon!("cloud"),
    },
    Glyph {
        id: "drive",
        name: "hosts.icon.drive",
        keywords: "Disk 磁盘 disk harddrive 存储",
        icon: || host_icon!("drive"),
    },
    Glyph {
        id: "shield",
        name: "hosts.icon.shield",
        keywords: "Security 安全 shield 防火墙",
        icon: || host_icon!("shield"),
    },
    Glyph {
        id: "globe",
        name: "hosts.icon.globe",
        keywords: "Website 网站 globe web 站点",
        icon: || host_icon!("globe"),
    },
    Glyph {
        id: "code",
        name: "hosts.icon.code",
        keywords: "Development 开发 code build 构建",
        icon: || host_icon!("code"),
    },
    Glyph {
        id: "radio",
        name: "hosts.icon.radio",
        keywords: "Radio 无线 telnet",
        icon: || Icon::new(AppIcon::Radio),
    },
    Glyph {
        id: "forward-local",
        name: "hosts.icon.forward_local",
        keywords: "forwarding port 端口转发 本地转发",
        icon: || Icon::default().data(include_bytes!("../../assets/forward-local.svg")),
    },
    Glyph {
        id: "forward-remote",
        name: "hosts.icon.forward_remote",
        keywords: "forwarding port 端口转发 远端转发 远程转发",
        icon: || Icon::default().data(include_bytes!("../../assets/forward-remote.svg")),
    },
    Glyph {
        id: "forward-dynamic",
        name: "hosts.icon.forward_dynamic",
        keywords: "forwarding port 端口转发 动态转发 socks5",
        icon: || Icon::default().data(include_bytes!("../../assets/forward-dynamic.svg")),
    },
];
const SYSTEMS: &[Glyph] = &[
    brand!("linux", "Linux", "tux 操作系统"),
    brand!("ubuntu", "Ubuntu", "linux 乌班图 乌邦图"),
    brand!("debian", "Debian", "linux 蝶变"),
    brand!("centos", "CentOS", "linux cent os"),
    brand!("archlinux", "Arch Linux", "arch linux"),
    brand!("alpinelinux", "Alpine Linux", "alpine linux"),
    brand!("rockylinux", "Rocky Linux", "rocky linux"),
    brand!("almalinux", "AlmaLinux", "alma linux"),
    brand!("opensuse", "openSUSE", "linux suse"),
    brand!("freebsd", "FreeBSD", "bsd"),
    brand!("windows", "Windows", "win microsoft 微软 视窗"),
    brand!("macos", "macOS", "mac osx apple 苹果"),
    brand!("android", "Android", "安卓"),
    brand!("openwrt", "OpenWrt", "路由器 router"),
];
const SOFTWARE: &[Glyph] = &[
    brand!("docker", "Docker", "容器 container"),
    brand!("kubernetes", "Kubernetes", "k8s 容器 集群"),
    brand!("nginx", "NGINX", "web 反向代理 网关"),
    brand!("caddy", "Caddy", "web 反向代理"),
    brand!("cloudflare", "Cloudflare", "cdn cf 网络"),
    brand!("mysql", "MySQL", "数据库 db"),
    brand!("postgresql", "PostgreSQL", "postgres pg pgsql 数据库 db"),
    brand!("redis", "Redis", "缓存 cache 数据库 db"),
    brand!("mongodb", "MongoDB", "mongo 数据库 db"),
    brand!("mariadb", "MariaDB", "数据库 db"),
    brand!("sqlite", "SQLite", "数据库 db"),
    brand!("elasticsearch", "Elasticsearch", "es 搜索 日志"),
    brand!("github", "GitHub", "git 代码 仓库"),
    brand!("gitlab", "GitLab", "git 代码 仓库 ci"),
    brand!("gitea", "Gitea", "git 代码 仓库"),
    brand!("ansible", "Ansible", "自动化 运维"),
    brand!("grafana", "Grafana", "监控 图表 dashboard"),
    brand!("prometheus", "Prometheus", "监控 metrics"),
    brand!("rabbitmq", "RabbitMQ", "消息队列 mq"),
    brand!("minio", "MinIO", "s3 对象存储"),
    brand!("proxmox", "Proxmox", "pve 虚拟化 虚拟机"),
    brand!("synology", "Synology", "nas 群晖 存储"),
    brand!("nextcloud", "Nextcloud", "云盘 存储"),
    brand!("jellyfin", "Jellyfin", "媒体 影音"),
    brand!("wordpress", "WordPress", "博客 网站"),
    brand!("podman", "Podman", "容器 container"),
    brand!("portainer", "Portainer", "容器 docker"),
    brand!("wireguard", "WireGuard", "网络 vpn"),
];

pub(super) const CATEGORIES: [&[Glyph]; 3] = [GENERAL, SYSTEMS, SOFTWARE];

pub(super) fn all() -> impl Iterator<Item = &'static Glyph> {
    CATEGORIES.into_iter().flatten()
}

pub(super) fn find(id: &str) -> Option<&'static Glyph> {
    all().find(|g| g.id == id)
}
