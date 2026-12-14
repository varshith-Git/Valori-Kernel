# Copyright (c) 2025 Varshith Gudur. Licensed under MIT OR Apache-2.0.
"""Ergonomic resource wrappers over the generated Valori client."""

from ._base import CollectionScoped, Resource
from .collections import AsyncCollection, AsyncCollections, Collection, Collections
from .graph import AsyncGraph, Graph
from .index import AsyncCollectionIndex, AsyncIndexConfig, CollectionIndex, IndexConfig
from .memory import AsyncMemory, Memory
from .node import (
    AsyncCluster,
    AsyncCommunity,
    AsyncCrypto,
    AsyncIngest,
    AsyncMeta,
    AsyncProof,
    AsyncSnapshots,
    AsyncStorage,
    AsyncTree,
    Cluster,
    Community,
    Crypto,
    Ingest,
    Meta,
    Proof,
    Snapshots,
    Storage,
    Tree,
)
from .operations import AsyncOperation, AsyncOperations, Operation, Operations
from .records import AsyncRecords, Records

__all__ = [
    "Resource",
    "CollectionScoped",
    "Collections",
    "Collection",
    "Records",
    "CollectionIndex",
    "IndexConfig",
    "Graph",
    "Memory",
    "Operations",
    "Operation",
    "Meta",
    "Ingest",
    "Tree",
    "Community",
    "Proof",
    "Snapshots",
    "Storage",
    "Cluster",
    "Crypto",
    "AsyncCollections",
    "AsyncCollection",
    "AsyncRecords",
    "AsyncCollectionIndex",
    "AsyncIndexConfig",
    "AsyncGraph",
    "AsyncMemory",
    "AsyncOperations",
    "AsyncOperation",
    "AsyncMeta",
    "AsyncIngest",
    "AsyncTree",
    "AsyncCommunity",
    "AsyncProof",
    "AsyncSnapshots",
    "AsyncStorage",
    "AsyncCluster",
    "AsyncCrypto",
]
