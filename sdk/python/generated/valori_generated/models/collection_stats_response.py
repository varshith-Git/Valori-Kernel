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
    from ..models.stats_graph_counts import StatsGraphCounts
    from ..models.stats_index_info import StatsIndexInfo
    from ..models.stats_storage_info import StatsStorageInfo


T = TypeVar("T", bound="CollectionStatsResponse")


@_attrs_define
class CollectionStatsResponse:
    """`GET /v1/namespaces/{name}/stats` — one collection's statistics.
    Authorization: `AuthContext::authorize_collection(name)` — the same
    check every other collection-scoped endpoint already uses.

        Attributes:
            graph (StatsGraphCounts):
            index (StatsIndexInfo):
            name (str): The name the caller requested — mutable, never used as an
                authorization identity (see `namespace_id` for the immutable one).
            namespace_id (int): The immutable collection identifier. Stable for the collection's
                entire lifetime; never reused even after the collection is dropped
                (see docs/OBSERVABILITY.md's "Architecture investigations" §B).
            records (int): O(records in this collection) — walks the collection's own
                per-namespace record list, never the whole database.
            schema_version (int):
            scope (str):
            storage (StatsStorageInfo): Phase 3 WP3.5 — storage accounting. Deliberately narrow: these are the
                only two fields in WP3.5's candidate list ("logical vector payload
                bytes", "metadata payload bytes") this data model can compute EXACTLY,
                in O(this collection's own record count) — summed in the same pass
                `records`/`graph.nodes` already walk, not a second traversal. Everything
                else in that list (graph storage, index storage, per-namespace physical
                database/WAL/snapshot storage) genuinely requires either a whole-database
                scan this phase's brief forbids, or a storage-layer redesign this phase's
                brief explicitly defers — see docs/OBSERVABILITY.md's statistics section.
                `physical_storage_bytes` is always `null`: WAL/snapshot artifacts are
                shared across every collection in the project, so there is no exact
                per-collection physical byte count to report, and this phase does not
                estimate one by proportional multiplication (explicitly forbidden —
                inaccurate across differing dimensions/metadata sizes/indexes/graph
                structure).
            created_at (Union[None, Unset, int]): Not available from `CollectionRegistry` today (no timestamp field
                exists on it) — `null`, never a fabricated value. See
                docs/OBSERVABILITY.md's stats section.
            dimension (Union[None, Unset, int]):
            metric (Union[None, Unset, str]):
            updated_at (Union[None, Unset, int]):
    """

    graph: "StatsGraphCounts"
    index: "StatsIndexInfo"
    name: str
    namespace_id: int
    records: int
    schema_version: int
    scope: str
    storage: "StatsStorageInfo"
    created_at: Union[None, Unset, int] = UNSET
    dimension: Union[None, Unset, int] = UNSET
    metric: Union[None, Unset, str] = UNSET
    updated_at: Union[None, Unset, int] = UNSET
    additional_properties: dict[str, Any] = _attrs_field(init=False, factory=dict)

    def to_dict(self) -> dict[str, Any]:
        graph = self.graph.to_dict()

        index = self.index.to_dict()

        name = self.name

        namespace_id = self.namespace_id

        records = self.records

        schema_version = self.schema_version

        scope = self.scope

        storage = self.storage.to_dict()

        created_at: Union[None, Unset, int]
        if isinstance(self.created_at, Unset):
            created_at = UNSET
        else:
            created_at = self.created_at

        dimension: Union[None, Unset, int]
        if isinstance(self.dimension, Unset):
            dimension = UNSET
        else:
            dimension = self.dimension

        metric: Union[None, Unset, str]
        if isinstance(self.metric, Unset):
            metric = UNSET
        else:
            metric = self.metric

        updated_at: Union[None, Unset, int]
        if isinstance(self.updated_at, Unset):
            updated_at = UNSET
        else:
            updated_at = self.updated_at

        field_dict: dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update(
            {
                "graph": graph,
                "index": index,
                "name": name,
                "namespace_id": namespace_id,
                "records": records,
                "schema_version": schema_version,
                "scope": scope,
                "storage": storage,
            }
        )
        if created_at is not UNSET:
            field_dict["created_at"] = created_at
        if dimension is not UNSET:
            field_dict["dimension"] = dimension
        if metric is not UNSET:
            field_dict["metric"] = metric
        if updated_at is not UNSET:
            field_dict["updated_at"] = updated_at

        return field_dict

    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        from ..models.stats_graph_counts import StatsGraphCounts
        from ..models.stats_index_info import StatsIndexInfo
        from ..models.stats_storage_info import StatsStorageInfo

        d = dict(src_dict)
        graph = StatsGraphCounts.from_dict(d.pop("graph"))

        index = StatsIndexInfo.from_dict(d.pop("index"))

        name = d.pop("name")

        namespace_id = d.pop("namespace_id")

        records = d.pop("records")

        schema_version = d.pop("schema_version")

        scope = d.pop("scope")

        storage = StatsStorageInfo.from_dict(d.pop("storage"))

        def _parse_created_at(data: object) -> Union[None, Unset, int]:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(Union[None, Unset, int], data)

        created_at = _parse_created_at(d.pop("created_at", UNSET))

        def _parse_dimension(data: object) -> Union[None, Unset, int]:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(Union[None, Unset, int], data)

        dimension = _parse_dimension(d.pop("dimension", UNSET))

        def _parse_metric(data: object) -> Union[None, Unset, str]:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(Union[None, Unset, str], data)

        metric = _parse_metric(d.pop("metric", UNSET))

        def _parse_updated_at(data: object) -> Union[None, Unset, int]:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(Union[None, Unset, int], data)

        updated_at = _parse_updated_at(d.pop("updated_at", UNSET))

        collection_stats_response = cls(
            graph=graph,
            index=index,
            name=name,
            namespace_id=namespace_id,
            records=records,
            schema_version=schema_version,
            scope=scope,
            storage=storage,
            created_at=created_at,
            dimension=dimension,
            metric=metric,
            updated_at=updated_at,
        )

        collection_stats_response.additional_properties = d
        return collection_stats_response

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
