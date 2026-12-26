from collections.abc import Mapping
from typing import (
    TYPE_CHECKING,
    Any,
    TypeVar,
    Union,
    cast,
)

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset

if TYPE_CHECKING:
    from ..models.ready_response import ReadyResponse
    from ..models.replication_info_schema import ReplicationInfoSchema
    from ..models.stats_graph_counts import StatsGraphCounts
    from ..models.usage_storage import UsageStorage


T = TypeVar("T", bound="NodeStatsResponse")


@_attrs_define
class NodeStatsResponse:
    """`GET /v1/stats` — node-wide statistics. Authorization:
    `AuthContext::authorize_project_wide()` — a collection-scoped key is
    rejected (403) regardless of its scope tier, exactly like every other
    project-wide endpoint (snapshot, storage, replication). This is also
    WP3.6's operator-restricted endpoint: node-wide totals and
    per-collection totals are two different privilege levels, and this one
    IS the restricted one.

        Attributes:
            collections (int):
            graph (StatsGraphCounts):
            mode (str):
            ready (ReadyResponse): Minimal, intentionally small response — never carries filesystem paths,
                credentials, cluster topology, customer identifiers, or any other
                diagnostic detail beyond "can this node serve traffic right now, and if
                not, which of a small closed set of reasons."
            records (int):
            schema_version (int):
            scope (str):
            storage (UsageStorage): The `storage` sub-object of `GET /v1/usage`.
            replication (Union['ReplicationInfoSchema', None, Unset]):
    """

    collections: int
    graph: "StatsGraphCounts"
    mode: str
    ready: "ReadyResponse"
    records: int
    schema_version: int
    scope: str
    storage: "UsageStorage"
    replication: Union["ReplicationInfoSchema", None, Unset] = UNSET
    additional_properties: dict[str, Any] = _attrs_field(init=False, factory=dict)

    def to_dict(self) -> dict[str, Any]:
        from ..models.replication_info_schema import ReplicationInfoSchema

        collections = self.collections

        graph = self.graph.to_dict()

        mode = self.mode

        ready = self.ready.to_dict()

        records = self.records

        schema_version = self.schema_version

        scope = self.scope

        storage = self.storage.to_dict()

        replication: Union[None, Unset, dict[str, Any]]
        if isinstance(self.replication, Unset):
            replication = UNSET
        elif isinstance(self.replication, ReplicationInfoSchema):
            replication = self.replication.to_dict()
        else:
            replication = self.replication

        field_dict: dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update(
            {
                "collections": collections,
                "graph": graph,
                "mode": mode,
                "ready": ready,
                "records": records,
                "schema_version": schema_version,
                "scope": scope,
                "storage": storage,
            }
        )
        if replication is not UNSET:
            field_dict["replication"] = replication

        return field_dict

    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        from ..models.ready_response import ReadyResponse
        from ..models.replication_info_schema import ReplicationInfoSchema
        from ..models.stats_graph_counts import StatsGraphCounts
        from ..models.usage_storage import UsageStorage

        d = dict(src_dict)
        collections = d.pop("collections")

        graph = StatsGraphCounts.from_dict(d.pop("graph"))

        mode = d.pop("mode")

        ready = ReadyResponse.from_dict(d.pop("ready"))

        records = d.pop("records")

        schema_version = d.pop("schema_version")

        scope = d.pop("scope")

        storage = UsageStorage.from_dict(d.pop("storage"))

        def _parse_replication(
            data: object,
        ) -> Union["ReplicationInfoSchema", None, Unset]:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            try:
                if not isinstance(data, dict):
                    raise TypeError()
                replication_type_1 = ReplicationInfoSchema.from_dict(data)

                return replication_type_1
            except:  # noqa: E722
                pass
            return cast(Union["ReplicationInfoSchema", None, Unset], data)

        replication = _parse_replication(d.pop("replication", UNSET))

        node_stats_response = cls(
            collections=collections,
            graph=graph,
            mode=mode,
            ready=ready,
            records=records,
            schema_version=schema_version,
            scope=scope,
            storage=storage,
            replication=replication,
        )

        node_stats_response.additional_properties = d
        return node_stats_response

    @property
    def additional_keys(self) -> list[str]:
        return list(self.additional_properties.keys())

    def __getitem__(self, key: str) -> Any:
        return self.additional_properties[key]

    def __setitem__(self, key: str, value: Any) -> None:
        self.additional_properties[key] = value

    def __delitem__(self, key: str) -> None:
        del self.additional_properties[key]

    def __contains__(self, key: str) -> bool:
        return key in self.additional_properties
