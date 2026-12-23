import { pageIdFrom } from "./ui/util";

// A page's own link (/pages/<id>) shows just that page: none of the app (its event stream, polling, browser panel).
const page = pageIdFrom(location.pathname);
if (page) void import("./ui/mount").then((m) => m.mountPage(page));
else void import("./app");
