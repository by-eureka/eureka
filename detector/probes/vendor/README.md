# Kernel probe provenance

The detector's two-sandbox replay is inspired by Meta's AutoformBot. The bundled `Audit.lean` is the upstream kernel probe at revision `00933ba4744655036f777ce15c14e216bf5b8d8c`, distributed under the accompanying MIT license. Eureka supplies the statement and observation probes alongside it. [Upstream source](https://github.com/facebookresearch/autoform-bot/blob/00933ba4744655036f777ce15c14e216bf5b8d8c/autoform_cli/probes/audit_probe.lean) · [License](LICENSE)

Eureka changes the two successful audit entry points to return the imported environment. The inventory can then describe exactly the declarations just audited without loading Mathlib a third time. Kernel replay retains its own fresh base import.

The [archived implementation review and test records](https://github.com/by-eureka/eureka/tree/d8d56ba12373239df43ba61e3cde74fbfc010c99/docs/autoform-bot) document the investigation at that revision.
